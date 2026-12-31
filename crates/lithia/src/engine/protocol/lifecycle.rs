// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A run's life: start, each poll's delivery and release, supersession, the end, and retirement (spec §7.3, §8).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Failure;
use crate::engine::diag;
use crate::engine::graph::ids;
use crate::engine::graph::ids::{NodeId, PropagationWindowId, RunId, Stamp};
use crate::engine::graph::lineage::{Lineage, LineagesByCreationPlace};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, NodeRef, Readers};
use crate::engine::graph::propagation_window::{PropagationWindowTokens, PropagationWindows};
use crate::engine::graph::scheduling::Scheduling;
use crate::engine::graph::scheduling::entries::{OpenEntry, RunReason};
use crate::engine::graph::scheduling::run_slot::{
    FirstPollsDue, RunSlot, ServedList, ServedPropagationWindow, WaitingInput, merge_served,
};
use crate::engine::graph::scheduling::{CreatorState, RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::{ending, support};
use crate::engine::protocol::after_unlock::{
    AfterUnlock, Release, drain, drain_returning_tokens, moved_on, release_or_fold,
};
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::deliver::{
    ServedPropagationWindows, deliver_after_the_run, deliver_children, deliver_into,
};
use crate::engine::protocol::link::{Standing, standing};
use crate::engine::protocol::propagate::{
    Causes, Seed, brought_since, entry_carry, fail_by_parents, parent_failures, rerun_in_child_window, settle,
    settle_input_that_waited, whole_propagation_windows_wait,
};
use crate::engine::run::control::RunControl;
use crate::engine::sync::MutexGuard;

/// Starts a queued run, unless it must wait or nothing is left to run: takes over the runnable entries and the
/// handover, and starts its body by `start_body`; returns tokens for the caller to close (spec §7.3 item 1).
// `start_body` is `TypedNode::start`: it enters `Pending`, and gives the run's id and what a block leaves alone.
pub(crate) fn start_run(
    node: &NodeRef,
    control: &Arc<RunControl>,
    start_body: &mut dyn FnMut() -> Option<(RunId, PropagationWindows)>,
    work: &mut AfterUnlock,
) -> PropagationWindowTokens {
    debug_assert!(work.is_drained(), "lithia: a step lent work another left undrained");
    let creator: Option<NodeRef> = node.lifetime().creator().and_then(|_: NodeId| node.lifetime().holder());
    // Propagation windows a cut rerun read its writes from, dropped once the lock is released.
    let mut suppress_from: PropagationWindows = Vec::new();
    let mut too_fast: Option<u64> = None;
    {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        sched.queued = false;
        let standing: Standing =
            if sched.body_run_state().run_in_flight.is_some() || node.lifetime().creator().is_none() {
                Standing::Free
            } else {
                standing(node, creator.as_ref())
            };
        // A `batches: WHOLE` node framed again meanwhile starts once that propagation window is ready too; a gated one,
        // which its creator decides first, once the creator has moved on.
        let waits: bool = sched.body_run_state().run_in_flight.is_some()
            || whole_propagation_windows_wait(node.as_node(), sched)
            || standing == Standing::Gated;
        if !waits {
            let protected: bool = !sched.body_run_state().handover.is_empty();
            let mut served: ServedList = std::mem::take(&mut sched.body_run_state().handover);
            // Whether an entry taken here has a reason that a parent's failure does not cancel.
            let mut outlasting: bool = false;
            sched.body_run_state().entries.take_where(
                |entry: &OpenEntry| entry.is_ready(),
                |entry: OpenEntry| {
                    outlasting |= !entry.reasons_outlasting_a_failure().is_empty();
                    let record: ServedPropagationWindow = ServedPropagationWindow {
                        carry: entry_carry(node.as_node(), &entry),
                        window: entry.window,
                        writers: entry.writers,
                        tokens: 1,
                        released: false,
                        children_counted: entry.children_counted,
                    };
                    merge_served(&mut served, record);
                },
            );
            // What waits for the last run's loads alone goes to its successor, which may serve the same window (spec §7.2).
            if let Some(due) = sched
                .body_run_state()
                .first_polls_due
                .as_deref_mut()
                .filter(|_: &&mut FirstPollsDue| !served.is_empty())
            {
                for record in std::mem::take(&mut due.served) {
                    merge_served(&mut served, record);
                }
            }
            let failing: Option<Causes> = if !served.is_empty() && !node.visible_state().is_ghost() {
                parent_failures(node, node.identity().shape.resilience)
            } else {
                None
            };
            if served.is_empty() {
                // Every entry it was queued for has left.
            } else if node.visible_state().is_ghost() {
                close_served(node, sched, served, work);
            } else if ending::last_emission_is_out(node.lifetime())
                || (standing == Standing::Free && !support::counts::is_reached(node.as_node(), sched))
            {
                // Let go of, and kept alive only by a task that runs it or ends its run, or by a reader not kept yet:
                // it owes this run, as after a failure, to what reaches it again (spec §7.2, Creator order).
                let runs: &mut RunSchedule = sched.body_run_state();
                (runs.owes_a_run, runs.ran_at) = (true, Stamp::NONE);
                close_served(node, sched, served, work);
            } else if let Some(causes) = failing {
                // Decided before a parent failed: the node fails instead, as `decide` would now.
                fail_by_parents(node.as_node(), sched, causes, work);
                // As in `decide`; and a protected start was to take over a superseded run, whose items nothing brings now.
                if protected || outlasting {
                    sched.body_run_state().ran_at = Stamp::NONE;
                }
                close_served(node, sched, served, work);
            } else if let Some((id, left_alone)) = start_body() {
                suppress_from = left_alone;
                sched.body_run_state().ran_at = ids::now();
                sched.body_run_state().owes_a_run = false;
                sched.body_run_state().whole_deferred = 0;
                control.set_id(id);
                control.set_scope(&served[0].window.scope);
                if let Some(creations) = sched.creations.as_deref_mut() {
                    suppress_from.append(&mut creations.cut_rerun_windows);
                }
                if !suppress_from.is_empty() {
                    // What the lineage wrote there by now: a run cut by a write from its own task
                    // may record its earlier writes only after the cut (spec §7.4, Case AA).
                    let mut suppress: Vec<NodeId> = Vec::new();
                    for window in &suppress_from {
                        for written in window.written_by(node.identity().writer) {
                            if !suppress.contains(&written) {
                                suppress.push(written);
                            }
                        }
                    }
                    control.set_cut_suppressed(suppress);
                }
                too_fast = sched.body_run_state().rate.count();
                sched.body_run_state().run_in_flight = Some(RunSlot::new(id, control.clone(), served, protected));
                work.take_generation(sched);
            } else {
                // A write overtook the block it was queued for, or disposal took its body.
                close_served(node, sched, served, work);
            }
        }
        moved_on(node, sched, work);
    }
    drop(creator);
    drop(suppress_from);
    if let Some(observed) = too_fast {
        diag::rerun_too_fast(node.identity().site, observed);
    }
    drain_returning_tokens(work)
}

/// Whether a write or a keyed refresh has overtaken `run`, the block it ran or runs: either moves its node's
/// run id past it (spec §7.3 item 5, §8).
fn is_overtaken(scheduling: &Scheduling, run: RunId) -> bool {
    scheduling.current_run.load(Ordering::SeqCst) != run
}

/// Releases unreleased records unchanged and closes their tokens; `sched` is the node's, locked.
pub(super) fn close_served(node: &NodeRef, sched: &mut SchedulingState, served: ServedList, work: &mut AfterUnlock) {
    let mut released: usize = 0;
    // A node stabilizes a changed state or error through the releases (spec §7.6, State and error stamps).
    let before: Stamp = ids::now();
    let stabilized: Stamp = node.stabilize();
    work.stabilized(node.as_node(), stabilized);
    for mut record in served {
        if !record.released {
            released += 1;
            let since: Stamp = brought_since(record.carry, before);
            record.carry = record.carry.max(stabilized);
            work.release(Release::unaddressed(node, &record, since));
        }
        if record.tokens > 0 {
            work.closes.add(record.window.clone(), record.tokens);
        }
    }
    address_releases(sched, work, released);
}

/// Gives the last `count` releases in `work`, gathered under the lock of `sched`'s node, the live edges to that node's
/// sub-nodes: those its obligations counted (spec §11.4, step 4; §7.6).
pub(super) fn address_releases(sched: &mut SchedulingState, work: &mut AfterUnlock, count: usize) {
    if count == 0 {
        return;
    }
    let mut readers: Readers = sched.readers(&SubNodesChanged::Every);
    let first: usize = work.releases.len() - count;
    for (at, release) in work.releases[first..].iter_mut().enumerate() {
        release.readers = if at + 1 == count { std::mem::take(&mut readers) } else { readers.clone() };
    }
}

/// How a run's poll ended.
pub(crate) enum PollOutcome {
    /// The body returned.
    Ended,
    /// The body awaits something; `emitted` if the poll emitted, whether or not a value changed.
    Suspended { emitted: bool },
    /// The body panicked, which failed its node (`end_by_panic`).
    Failed,
}

/// What a poll of a run's body gave.
pub(crate) struct PolledBody {
    pub(crate) batch: Batch,
    pub(crate) outcome: PollOutcome,
    /// The newest stamp the items of the poll took, or none.
    pub(crate) newest: Stamp,
    /// Whether it emitted the node's own value, changed or not.
    pub(crate) own_value: bool,
    /// The version clock as the poll began: its items changed after it.
    pub(crate) since: Stamp,
    /// The child windows opened for the first polls of the loads that a later poll of its run handed over, whose items
    /// they take too; none in a run's first poll, or for a poll that handed nothing over.
    pub(crate) opened: ServedPropagationWindows,
}

/// Ends a poll of `control`'s run that panicked with `message`: the node fails, and what its runs handed over goes on; a
/// superseded run's is nobody's failure (spec §3.7 rule 5, §9.1).
pub(crate) fn end_by_panic(node: &NodeRef, control: &RunControl, message: &str) -> PollOutcome {
    let mut outcome: PollOutcome = PollOutcome::Ended;
    diag::run_panicked(node.identity().site, message);
    {
        // Only the current run fails the node, as only it publishes: disposal, run starts, and what replaces a block are
        // held off.
        let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
        let guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        if guard.run_slot().is_some_and(|slot: &RunSlot| slot.id == control.id()) {
            node.while_run_is_current(Some(control), None, &mut || {
                node.body_failed(Failure::new(message, *node.identity().site));
                outcome = PollOutcome::Failed;
            });
        }
    }
    outcome
}

/// Delivers a poll's batch and, at the run's first poll, releases the children.
/// Returns tokens for the caller to close once it holds no strong reference to the node.
pub(crate) fn after_poll(
    node: &NodeRef,
    control: &Arc<RunControl>,
    polled: PolledBody,
    work: &mut AfterUnlock,
) -> PropagationWindowTokens {
    let PolledBody { batch, outcome, newest: own_stamp, own_value, since: polled_at, opened }: PolledBody = polled;
    debug_assert!(work.is_drained(), "lithia: a step lent work another left undrained");
    debug_assert!(
        control.id() <= node.scheduling().current_run.load(Ordering::Relaxed),
        "lithia: a run's id is ahead of its node's count"
    );
    let first: bool = !control.first_release_done();
    // What an earlier run left the node to await, where this one ends without giving it a value.
    let mut dropped: DroppedLoads = DroppedLoads::default();
    let snapshot: Option<(ServedPropagationWindows, ServedPropagationWindows, bool, Stamp, bool)> = {
        let guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        match guard.run_slot() {
            Some(slot) if slot.id == control.id() => {
                let superseded: bool = slot.restart || control.is_cancelled();
                // A run's passing `Pending` is no state unless the poll leaves the run suspended, or its body ended with
                // a load under way; a run superseded meanwhile, or a block a keyed refresh replaced, leaves its
                // successor to show either (spec §7.6).
                if !superseded && !is_overtaken(node.scheduling(), control.id()) {
                    let goes_on: bool = matches!(outcome, PollOutcome::Suspended { .. });
                    let is_last: bool = (own_value || !goes_on)
                        && ending::note_emission(node.as_node(), &guard, Some(control.id()), None);
                    match &outcome {
                        PollOutcome::Suspended { .. } if !is_last => node.visible_state().show_pending(),
                        // The body of a node that ends with this emission goes no further.
                        PollOutcome::Suspended { .. } | PollOutcome::Ended | PollOutcome::Failed => {
                            dropped = node.visible_state().body_ended(control.id());
                        }
                    }
                }
                // A node stabilizes a changed state or error with its release, or through child windows after its first
                // poll; a run that fails after releasing its propagation windows reaches its children through child
                // windows (spec §9.2). One superseded within its first poll before it published anything stabilizes
                // nothing: its `Pending` passes until its successor suspends, publishes or ends.
                let stabilized: Stamp = node.stabilize();
                let stabilizes: bool = (matches!(outcome, PollOutcome::Failed) || stabilized.is_some()) && !first;
                // The served propagation windows are copied only when there is something to deliver into them.
                let delivers: bool = !batch.is_empty() || (!first && (own_stamp.is_some() || stabilizes));
                let served: ServedPropagationWindows = if delivers {
                    slot.served
                        .iter()
                        .map(|s: &ServedPropagationWindow| (s.window.clone(), s.writers.clone()))
                        .collect()
                } else {
                    Vec::new()
                };
                // A first item's propagation windows an earlier run released already; usually none.
                let released: ServedPropagationWindows = if first && own_stamp.is_some() {
                    slot.served
                        .iter()
                        .filter(|s: &&ServedPropagationWindow| s.released)
                        .map(|s: &ServedPropagationWindow| (s.window.clone(), s.writers.clone()))
                        .collect()
                } else {
                    Vec::new()
                };
                Some((served, released, superseded, stabilized, stabilizes))
            }
            _ => None,
        }
    };
    dropped.wake();
    let Some((served, released, cancelled, stabilized, stabilizes)) = snapshot else {
        // The run was torn down meanwhile; its writes and what it emitted are applied and still propagate, and what it
        // changed is stabilized: outputs outlive a host-node disposed of as its body emits (spec §10.5).
        let stabilized: Stamp = node.stabilize();
        if stabilized.is_some() {
            node.wake_state_streams();
        }
        return deliver_after_the_run(node, batch, own_stamp.max(stabilized), polled_at, &control.scope());
    };
    if stabilized.is_some() {
        node.wake_state_streams();
    }
    let mut pending: PropagationWindowTokens = PropagationWindowTokens::new();
    if first {
        control.set_first_release_done();
        pending.append(deliver_into(batch, &served, Some(node.identity().writer), None));
        if !released.is_empty() {
            // A published item reaches the children of propagation windows released already as a later item does.
            pending.append(deliver_children(node, &released, &opened, Batch::default(), own_stamp, polled_at, false));
        }
    } else {
        // A published item is delivered even if the run was superseded since it published.
        let stamp: Stamp = own_stamp.max(stabilized);
        pending.append(deliver_children(node, &served, &opened, batch, stamp, polled_at, stabilizes));
    }
    if cancelled {
        let handed_over: Stamp = own_stamp.max(stabilized);
        if first && handed_over.is_some() {
            carry_published(node, control, handed_over);
        }
        if !matches!(outcome, PollOutcome::Suspended { .. }) {
            pending.append(finalize(node, control, RunEnd::Finished, work));
        }
        return pending;
    }
    {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        let mut released: usize = 0;
        let RunSchedule { run_in_flight, entries, .. } = sched.body_run_state();
        if let Some(slot) = run_in_flight.as_mut().filter(|slot: &&mut RunSlot| slot.id == control.id()) {
            // What failed the node meanwhile left its window among these, to be released with the state it made.
            let joined: Stamp = if first { node.stabilize() } else { Stamp::NONE };
            work.stabilized(node.as_node(), joined);
            let stabilized: Stamp = stabilized.max(joined);
            for record in slot.served.iter_mut() {
                if first && !record.released {
                    record.released = true;
                    let since: Stamp = brought_since(record.carry, polled_at);
                    record.carry = record.carry.max(own_stamp).max(stabilized);
                    released += usize::from(release_or_fold(entries, node, record, since, work));
                }
                if record.tokens > 0 {
                    work.closes.add(record.window.clone(), record.tokens);
                    record.tokens = 0;
                }
            }
        }
        address_releases(sched, work, released);
        if matches!(outcome, PollOutcome::Suspended { emitted: true }) {
            protection_ends(node, sched, control.id(), work);
        }
        if matches!(outcome, PollOutcome::Suspended { .. }) {
            settle_input_that_waited(node, sched, work);
        }
    }
    pending.append(drain_returning_tokens(work));
    if matches!(outcome, PollOutcome::Ended | PollOutcome::Failed) {
        pending.append(finalize(node, control, RunEnd::Finished, work));
    }
    pending
}

/// Ends, in one section, a run whose first poll returned with nothing to deliver, as `after_poll` and
/// `finalize` would (spec §7.3 items 1–2); `None`, changing nothing, where `after_poll` must instead.
pub(crate) fn end_first_poll(
    node: &NodeRef,
    control: &Arc<RunControl>,
    (own_stamp, polled_at): (Stamp, Stamp),
    work: &mut AfterUnlock,
) -> Option<PropagationWindowTokens> {
    debug_assert!(
        control.id() <= node.scheduling().current_run.load(Ordering::Relaxed),
        "lithia: a run's id is ahead of its node's count"
    );
    debug_assert!(work.is_drained(), "lithia: a step lent work another left undrained");
    let let_go: Option<LineagesByCreationPlace>;
    {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        // A superseded, cancelled or torn-down run, or an item owed to propagation windows an earlier run released
        // (delivered through child windows), goes through `after_poll`.
        let slot: RunSlot = match sched.body_run_state().run_in_flight.take() {
            Some(slot)
                if slot.id == control.id()
                    && !slot.restart
                    && !control.is_cancelled()
                    && !(own_stamp.is_some()
                        && slot.served.iter().any(|record: &ServedPropagationWindow| record.released)) =>
            {
                slot
            }
            other => {
                sched.body_run_state().run_in_flight = other;
                return None;
            }
        };
        control.set_first_release_done();
        if !is_overtaken(node.scheduling(), slot.id) {
            ending::note_emission(node.as_node(), sched, Some(slot.id), None);
            work.dropped_loads.append(node.visible_state().body_ended(slot.id));
        }
        // As `after_poll` at a first item, each record is released with the item's stamp (spec §7.3 item 2).
        let_go = end_unsuperseded(node, sched, slot, (own_stamp, polled_at), RunEnd::Finished, work);
    }
    // The children are released before the tokens close, which the caller does (spec §11.4 step 6).
    Some(drain_end(node.as_node(), work, let_go))
}

/// Ends, under its node's lock `sched`, the run of `slot` with no successor there, releasing what it served with
/// `own_stamp`, taken after `polled_at`; returns the places it let go of, to drop unlocked (spec §7.3, §7.4, §8).
#[inline(always)]
fn end_unsuperseded(
    node: &NodeRef,
    sched: &mut SchedulingState,
    slot: RunSlot,
    (own_stamp, polled_at): (Stamp, Stamp),
    end: RunEnd,
    work: &mut AfterUnlock,
) -> Option<LineagesByCreationPlace> {
    let RunSlot { served, waiting_input, .. }: RunSlot = slot;
    // Each record not yet released is released, or folded into an entry opened meanwhile; a poll before this end has
    // closed its tokens already.
    let mut released: usize = 0;
    let stabilized: Stamp = node.stabilize();
    work.stabilized(node.as_node(), stabilized);
    for mut record in served {
        if !record.released {
            let since: Stamp = brought_since(record.carry, polled_at);
            record.carry = record.carry.max(own_stamp).max(stabilized);
            released += usize::from(release_or_fold(&mut sched.body_run_state().entries, node, &record, since, work));
        }
        if record.tokens > 0 {
            work.closes.add(record.window, record.tokens);
        }
    }
    address_releases(sched, work, released);
    // Keyed nodes it did not reclaim are let go, and its creations' lineages are the ones the next run finds (§7.4).
    work.drain_holdover(sched);
    let let_go: Option<LineagesByCreationPlace> = node
        .lifetime()
        .lineage()
        .or(sched.creations.as_deref().and_then(|creations: &CreatorState| creations.root_lineage.as_ref()))
        .map(|lineage: &Arc<Lineage>| lineage.rotate());
    if !work.released.is_empty() {
        sched.releasing = true;
    }
    let follow_up: bool = !whole_propagation_windows_wait(node.as_node(), sched)
        && sched.body_run_state().entries.values().any(|entry: &OpenEntry| entry.is_ready());
    if end == RunEnd::Finished && follow_up && !sched.queued && !node.visible_state().is_ghost() {
        sched.queued = true;
        work.spawns.push(node.clone());
    }
    if end == RunEnd::Finished && !waiting_input.is_empty() {
        rerun_on_waiting_input(node, sched, waiting_input, work);
    }
    moved_on(node, sched, work);
    let_go
}

/// Fails a node, unless it was disposed, for a runtime that shut down with its run (spec §11.3).
fn fail_as_the_runtime_shut_down(node: &NodeRef) {
    if !node.visible_state().is_ghost() {
        node.body_failed(Failure::new("runtime shut down", *node.identity().site));
    }
}

/// Carries out a run end's `work` once its node's lock is released, after dropping the places `let_go`; returns the
/// tokens for the caller to close.
#[inline(always)]
fn drain_end(
    node: &dyn AnyNode,
    work: &mut AfterUnlock,
    let_go: Option<LineagesByCreationPlace>,
) -> PropagationWindowTokens {
    drop(let_go);
    let releasing: bool = !work.released.is_empty();
    let closes: PropagationWindowTokens = drain_returning_tokens(work);
    if releasing {
        node.scheduling().lock().releasing = false;
        crate::testing::progress::bump();
    }
    closes
}

/// A superseded run's first poll published an item or stabilized a state or error, the newest at `stamp`: the run that
/// takes its windows over releases them with it, so the children see the change even if that run changes nothing.
pub(super) fn carry_published(node: &NodeRef, control: &Arc<RunControl>, stamp: Stamp) {
    let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
    if let Some(slot) =
        guard.body_run_state().run_in_flight.as_mut().filter(|slot: &&mut RunSlot| slot.id == control.id())
    {
        for record in slot.served.iter_mut().filter(|record: &&mut ServedPropagationWindow| !record.released) {
            record.carry = record.carry.max(stamp);
        }
    }
}

/// Reruns `node` on input that settled while it waited for a run, that of each scope in a child window of the newest it
/// settled there, on the chains it came by; the runs coalesce, as those of any entries due at once (spec §7.2, §7.3 item 4).
fn rerun_on_waiting_input(
    node: &NodeRef,
    sched: &mut SchedulingState,
    waiting: Vec<WaitingInput>,
    work: &mut AfterUnlock,
) {
    for input in waiting {
        rerun_in_child_window(
            node,
            sched,
            &input.window,
            &input.writers,
            Seed::WaitingInput(input.newest, input.due),
            work,
        );
    }
}

/// Ends the protection of the run `run` that took over another's propagation windows, whose poll emitted, changed or
/// not, and has released them: input that waited for it supersedes it now (spec §7.3 item 4).
fn protection_ends(node: &NodeRef, sched: &mut SchedulingState, run: RunId, work: &mut AfterUnlock) {
    let RunSchedule { run_in_flight: slot, entries, ran_at, .. } = sched.body_run_state();
    let Some(slot) = slot.as_mut().filter(|slot: &&mut RunSlot| slot.id == run && slot.protected) else {
        return;
    };
    slot.protected = false;
    // As in `decide`: an entry runnable only for a reflow waits for the run to end.
    let waiting: bool = entries.values().any(|entry: &OpenEntry| entry.is_ready() && !entry.reflow_only(*ran_at));
    // The run itself is polling, so it needs no wake.
    if waiting && !slot.restart {
        slot.supersede(node.identity().site, work);
    }
    let due: Vec<WaitingInput> =
        slot.waiting_input.extract_if(.., |input: &mut WaitingInput| !input.is_reflow_only(*ran_at)).collect();
    rerun_on_waiting_input(node, sched, due, work);
}

/// Why a run stopped.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunEnd {
    /// The body returned or panicked, or the run was aborted at a poll boundary.
    Finished,
    /// The node's runtime shut down.
    Shutdown,
}

/// Ends a run: hands its propagation windows to the next run if superseded, otherwise closes them.
/// Returns tokens for the caller to close once it holds no strong reference to the node.
pub(crate) fn finalize(
    node: &NodeRef,
    control: &Arc<RunControl>,
    end: RunEnd,
    work: &mut AfterUnlock,
) -> PropagationWindowTokens {
    end_run(node, control, end, work).unwrap_or_default()
}

/// `finalize`, or `None`, changing nothing, if the run is no longer its node's.
fn end_run(
    node: &NodeRef,
    control: &Arc<RunControl>,
    end: RunEnd,
    work: &mut AfterUnlock,
) -> Option<PropagationWindowTokens> {
    debug_assert!(work.is_drained(), "lithia: a step lent work another left undrained");
    let mut let_go: Option<LineagesByCreationPlace> = None;
    {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        let slot: RunSlot = match sched.body_run_state().run_in_flight.take() {
            Some(slot) if slot.id == control.id() => slot,
            other => {
                sched.body_run_state().run_in_flight = other;
                return None;
            }
        };
        let restart: bool = slot.restart && end == RunEnd::Finished && !node.visible_state().is_ghost();
        if restart || control.is_cancelled() {
            work.take_generation(sched);
        }
        if restart {
            if !work.released.is_empty() {
                sched.releasing = true;
            }
            let handover: &mut ServedList = &mut sched.body_run_state().handover;
            for record in slot.served {
                merge_served(handover, record);
            }
            // Input that waited for it goes on with the next run, which starts after it. Some may have come in an older
            // propagation window of its scope that the run serves, so each of those keeps its writers too (spec §7.4).
            for input in slot.waiting_input {
                let same_scope =
                    |record: &&mut ServedPropagationWindow| Arc::ptr_eq(&record.window.scope, &input.window.scope);
                for record in handover.iter_mut().filter(same_scope) {
                    record.writers.union(&input.writers);
                }
                merge_served(handover, input.into_released());
            }
            if !sched.queued {
                sched.queued = true;
                work.spawns.push(node.clone());
            }
            moved_on(node, sched, work);
        } else {
            if end == RunEnd::Shutdown {
                // The node fails before the release stabilizes, so nothing sees it `Ready` first (spec §9.2, §11.3).
                fail_as_the_runtime_shut_down(node);
            }
            // Every change of its polls was delivered as each ended; a release now brings no other.
            let_go = end_unsuperseded(node, sched, slot, (Stamp::NONE, ids::now()), end, work);
        }
    }
    Some(drain_end(node.as_node(), work, let_go))
}

/// Gives up on a node whose run task was dropped because its runtime shut down (spec §11.3).
pub(crate) fn abandon(node: &NodeRef, control: &Arc<RunControl>) -> PropagationWindowTokens {
    // The propagation windows the dropped run served: their children are told of the failure (spec §9.2).
    let served: ServedPropagationWindows = {
        let guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        match guard.run_slot() {
            Some(slot) if slot.id == control.id() => {
                slot.served.iter().map(|s: &ServedPropagationWindow| (s.window.clone(), s.writers.clone())).collect()
            }
            _ => Vec::new(),
        }
    };
    // Ending the run fails the node, stabilized with its releases.
    let mut work: AfterUnlock = AfterUnlock::default();
    let ended: Option<PropagationWindowTokens> = end_run(node, control, RunEnd::Shutdown, &mut work);
    let failed: bool = ended.is_some();
    let mut pending: PropagationWindowTokens = ended.unwrap_or_default();
    {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        if sched.body_run_state().run_in_flight.is_some() {
            return pending;
        }
        sched.queued = false;
        // Failed before what is left settles, so each release stabilizes the failure.
        if !failed {
            fail_as_the_runtime_shut_down(node);
        }
        let ready: Vec<PropagationWindowId> = sched
            .body_run_state()
            .entries
            .iter()
            .filter(|(_, entry): &(&PropagationWindowId, &OpenEntry)| entry.due.contains(RunReason::RUNNABLE))
            .map(|(id, _): (&PropagationWindowId, &OpenEntry)| *id)
            .collect();
        for window in ready {
            settle(node, sched, window, &mut work);
        }
        let handover: ServedList = std::mem::take(&mut sched.body_run_state().handover);
        close_served(node, sched, handover, &mut work);
    }
    let ghost: bool = node.visible_state().is_ghost();
    pending.append(drain_returning_tokens(&mut work));
    // Stabilized whether or not a child is left to reach, so its readers see the failure (spec §3.4); the propagation
    // windows released before it carry the stamp that stabilized it, which their children's readers of the state test.
    let stabilized: Stamp = if ghost {
        Stamp::NONE
    } else {
        if node.stabilize().is_some() {
            node.wake_state_streams();
        }
        node.stabilized_stamp()
    };
    if !ghost && !served.is_empty() {
        // They were released before the node failed: the failure reaches them as an item that changed nothing.
        pending.append(deliver_children(node, &served, &Vec::new(), Batch::default(), stabilized, stabilized, true));
    }
    pending
}

/// Stops an async source's running block if a write or a keyed refresh has overtaken it; a block started since is left
/// alone, however late the caller comes (spec §7.3 item 5, §8).
pub(crate) fn kill_overtaken_run(node: &NodeRef) {
    let control: Option<Arc<RunControl>> = node
        .scheduling()
        .lock()
        .run_slot()
        .filter(|slot: &&RunSlot| is_overtaken(node.scheduling(), slot.id) && !slot.control.is_cancelled())
        .map(|slot: &RunSlot| slot.control.clone());
    if let Some(control) = control {
        control.cancel();
        diag::DiagnosticAfterUnlock::Superseded { site: node.identity().site, run: control.id() }.emit();
        control.wake();
    }
}

/// Releases what the last run of an async source created, and the loads it handed over, once a write that moved the node
/// to `overtaken_by` dropped those: a run in flight does so as it stops, and one started since did (spec §8, §10.1).
pub(crate) fn release_creations_of_ended_run(node: &NodeRef, overtaken_by: RunId) {
    let mut work: AfterUnlock = AfterUnlock::default();
    {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        if sched.run_slot().is_some() || is_overtaken(node.scheduling(), overtaken_by) {
            return;
        }
        work.take_generation(sched);
        work.drain_holdover(sched);
        sched.releasing |= !work.released.is_empty();
    }
    drain_end(node.as_node(), &mut work, None).close();
}

/// Settles every entry and run of a node that can no longer run; used by disposal.
pub(crate) fn retire(node: &NodeRef) {
    let mut work: AfterUnlock = AfterUnlock::default();
    let control: Option<Arc<RunControl>> = {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        let sched: &mut SchedulingState = &mut guard;
        // A plain source has no run state: it never runs, and nothing frames or seeds it.
        let windows: Vec<PropagationWindowId> =
            sched.run_state().map_or_else(Vec::new, |runs: &RunSchedule| runs.entries.keys().copied().collect());
        for window in windows {
            settle(node, sched, window, &mut work);
        }
        let handover: ServedList =
            sched.run_state_mut().map(|runs: &mut RunSchedule| std::mem::take(&mut runs.handover)).unwrap_or_default();
        close_served(node, sched, handover, &mut work);
        sched.queued = false;
        moved_on(node, sched, &mut work);
        match sched.run_state_mut().and_then(|runs: &mut RunSchedule| runs.run_in_flight.take()) {
            Some(slot) => {
                let control: Arc<RunControl> = slot.control.clone();
                close_served(node, sched, slot.served, &mut work);
                Some(control)
            }
            None => None,
        }
    };
    if let Some(control) = control {
        control.cancel();
        control.wake();
    }
    drain(&mut work);
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::{DerivedHandle, SourceHandle};
    use crate::api::options::{Options, Policies};
    use crate::api::site::{Site, SupportHeldCounter};
    use crate::engine::graph::async_block::{AsyncBlock, BlockCode, CurrentBlock};
    use crate::engine::graph::node::{ChangeSender, ChangeSeq, TypedNodeRef, typed};
    use crate::engine::graph::parts::{BodyPart, ReplacedCode, StartedRun};
    use crate::engine::graph::visible_state::phase;
    use crate::engine::sync::AtomicUsize;
    use crate::expand::capture::Captured;
    use crate::expand::create::{derived, node_handle_of, source};
    use crate::expand::options::DefaultComparator;
    use crate::{ErrorReader, State, StateReader};
    use futures_core::Stream;
    use std::pin::Pin;
    use std::task::{Context, Poll, Wake, Waker};

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SupportHeldCounter = SupportHeldCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "node", "", "", &HELD);

    /// A waker that counts its wakes, and those that came while `node`'s scheduling lock was held, its write lock, or
    /// the lock of its streams' senders: on a runtime of one thread, by the thread waking it.
    struct LockProbe {
        node: NodeRef,
        wakes: AtomicUsize,
        locked: AtomicUsize,
        write_locked: AtomicUsize,
        streams_locked: AtomicUsize,
    }

    impl Wake for LockProbe {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::SeqCst);
            if self.node.scheduling().state.is_locked() {
                self.locked.fetch_add(1, Ordering::SeqCst);
            }
            if self.node.scheduling().write_lock.is_locked() {
                self.write_locked.fetch_add(1, Ordering::SeqCst);
            }
            if self.node.visible_state().changes.is_locked() || self.node.visible_state().stamps.watchers.is_locked() {
                self.streams_locked.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    impl LockProbe {
        fn new(node: NodeRef) -> Arc<LockProbe> {
            Arc::new(LockProbe {
                node,
                wakes: AtomicUsize::new(0),
                locked: AtomicUsize::new(0),
                write_locked: AtomicUsize::new(0),
                streams_locked: AtomicUsize::new(0),
            })
        }

        /// Polls `stream` with this probe as its waker until it waits, so the next change wakes the probe.
        fn arm<S: Stream + Unpin>(self: &Arc<Self>, stream: &mut S) {
            let waker: Waker = Waker::from(self.clone());
            let mut cx: Context<'_> = Context::from_waker(&waker);
            while let Poll::Ready(Some(_)) = Pin::new(&mut *stream).poll_next(&mut cx) {}
        }
    }

    /// Counts from now on the stabilizations that change `node`'s state or error: each wakes their streams once.
    fn stabilizations(node: &dyn AnyNode) -> tokio::sync::watch::Receiver<ChangeSeq> {
        let mut slot: MutexGuard<'_, Option<ChangeSender>> = node.visible_state().stamps.watchers.lock();
        slot.get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe()
    }

    #[test]
    fn a_run_its_runtime_drops_is_stabilized_failed_and_never_ready_first() {
        let doomed: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let (input, node): (SourceHandle<u32>, DerivedHandle<u32>) = doomed.block_on(async {
            let input: SourceHandle<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            // Suspended for good once its first poll has released its propagation windows.
            let node: DerivedHandle<u32> = crate::expand::create::derived_async(
                &SITE,
                &[node_handle_of(&input)],
                &Captured::default(),
                0,
                std::future::pending::<u32>,
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            );
            crate::api::free::flush().await;
            (input, node)
        });
        let erased: NodeRef = node.node.erased();
        assert_eq!(erased.visible_state().state(), State::Pending);
        let stabilizes: tokio::sync::watch::Receiver<ChangeSeq> = stabilizations(erased.as_node());
        drop(doomed);
        assert_eq!(erased.visible_state().state(), State::Failed);
        let error: Option<Arc<Failure>> = erased.visible_state().stabilized_error();
        assert_eq!(error.map(|failure: Arc<Failure>| failure.message.clone()).as_deref(), Some("runtime shut down"));
        assert_eq!(*stabilizes.borrow(), 1, "the shutdown stabilized a state between `Pending` and `Failed`");
        drop((input, node));
    }

    #[test]
    fn what_a_node_stabilizes_follows_its_phase_alone() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceHandle<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let node: DerivedHandle<u32> = derived(
                &SITE,
                &[node_handle_of(&input)],
                &Captured::default(),
                0,
                || 0,
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            );
            // Not run yet, on a runtime of one thread this task holds: `Pending` from its creation, which its first
            // run's passage leaves stabilized.
            let erased: NodeRef = node.node.erased();
            assert_eq!(erased.visible_state().state(), State::Pending);
            erased.visible_state().begin_run();
            assert_eq!(erased.stabilize(), Stamp::NONE);
            erased.visible_state().succeed(phase::PENDING);
            assert!(erased.stabilize().is_some() && erased.visible_state().state() == State::Ready);
            // A later run's `Pending` is stabilized only once a poll lets it be, and no longer once an item clears it.
            erased.visible_state().begin_run();
            assert_eq!(erased.stabilize(), Stamp::NONE, "a synchronous run's passing `Pending` is never stabilized");
            erased.visible_state().show_pending();
            assert!(erased.stabilize().is_some() && erased.visible_state().state() == State::Pending);
            erased.visible_state().succeed(phase::PENDING);
            assert!(erased.stabilize().is_some() && erased.visible_state().state() == State::Ready);
            // A node no longer pending stabilizes no `Pending`.
            erased.visible_state().show_pending();
            assert_eq!(erased.stabilize(), Stamp::NONE);
        });
    }

    #[test]
    fn a_stabilization_wakes_state_and_error_streams_with_no_scheduling_lock_held() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceHandle<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let read: SourceHandle<u32> = input.clone();
            // Fails on an odd input: its next run, which succeeds, ends in one section that stabilizes under its lock.
            let failing: DerivedHandle<u32> = derived(
                &SITE,
                &[node_handle_of(&input)],
                &Captured::default(),
                0,
                move || -> u32 {
                    let value: u32 = *read.get();
                    assert!(value.is_multiple_of(2), "an odd input");
                    value
                },
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            );
            // Fails through its parent as an entry settles, which stabilizes under its lock too (spec §9.2).
            let strict: DerivedHandle<u32> = derived(
                &SITE,
                &[node_handle_of(&failing)],
                &Captured::default(),
                0,
                || 0,
                Options::new(Policies::new().resilience(crate::api::options::resilience::NONE)),
                |_: DefaultComparator<u32>| None,
            );
            crate::api::free::flush().await;
            let state: Arc<LockProbe> = LockProbe::new(failing.node.erased());
            let error: Arc<LockProbe> = LockProbe::new(strict.node.erased());
            let mut states: StateReader = failing.node.state();
            let mut errors: ErrorReader = strict.node.error();
            state.arm(&mut states);
            error.arm(&mut errors);
            input.set(1);
            crate::api::free::flush().await;
            assert_eq!(*failing.node.state().get(), State::Failed);
            assert!(strict.node.error().get().is_some(), "its parent failed it");
            state.arm(&mut states);
            input.set(2);
            crate::api::free::flush().await;
            assert_eq!(*failing.node.state().get(), State::Ready);
            for probe in [&state, &error] {
                assert!(probe.wakes.load(Ordering::SeqCst) > 0, "a stabilization woke no stream");
                assert_eq!(probe.locked.load(Ordering::SeqCst), 0, "a stream was woken under a scheduling lock");
                assert_eq!(
                    probe.streams_locked.load(Ordering::SeqCst),
                    0,
                    "a stream was woken under its sender's lock"
                );
            }
        });
    }

    #[test]
    fn a_change_wakes_its_values_streams_with_no_lock_of_its_node_held() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceHandle<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let read: SourceHandle<u32> = input.clone();
            let doubled: DerivedHandle<u32> = derived(
                &SITE,
                &[node_handle_of(&input)],
                &Captured::default(),
                0,
                move || -> u32 { *read.get() * 2 },
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            );
            crate::api::free::flush().await;
            // A write lands under its node's write lock, a run's item under its code's lock too (spec §11.4 step 1).
            let written: Arc<LockProbe> = LockProbe::new(input.node.erased());
            let run: Arc<LockProbe> = LockProbe::new(doubled.node.erased());
            let mut writes: crate::Changes<u32> = input.changes();
            let mut items: crate::Changes<u32> = doubled.changes();
            written.arm(&mut writes);
            run.arm(&mut items);
            input.set(1);
            crate::api::free::flush().await;
            assert_eq!(*doubled.get(), 2);
            for probe in [&written, &run] {
                assert!(probe.wakes.load(Ordering::SeqCst) > 0, "a change woke no stream");
                assert_eq!(probe.write_locked.load(Ordering::SeqCst), 0, "a stream was woken under a write lock");
                assert_eq!(probe.locked.load(Ordering::SeqCst), 0, "a stream was woken under a scheduling lock");
                assert_eq!(
                    probe.streams_locked.load(Ordering::SeqCst),
                    0,
                    "a stream was woken under its sender's lock"
                );
            }
        });
    }

    #[test]
    fn closing_served_propagation_windows_releases_the_unreleased_ones_to_the_children_and_closes_the_tokens_of_all() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
        let input: SourceHandle<u32> =
            source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
        let reader: DerivedHandle<u32> = derived(
            &SITE,
            &[node_handle_of(&input)],
            &Captured::default(),
            0,
            || 0,
            Options::new(Policies::new()),
            |_: DefaultComparator<u32>| None,
        );
        let node: NodeRef = input.node.erased();
        let scope: Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        let mut served: ServedList = ServedList::new();
        for (released, tokens) in [(true, 1), (false, 0), (false, 1)] {
            let window: Arc<crate::engine::graph::propagation_window::PropagationWindow> =
                crate::engine::graph::propagation_window::PropagationWindow::root(&scope);
            for _ in 0..tokens {
                window.open_token();
            }
            served.push(ServedPropagationWindow {
                window,
                writers: crate::engine::graph::sets::WriterSet::new(),
                tokens,
                released,
                carry: crate::engine::graph::ids::Stamp::NONE,
                children_counted: true,
            });
        }
        let mut work: AfterUnlock = AfterUnlock::default();
        {
            let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
            close_served(&node, &mut sched, served, &mut work);
        }
        assert_eq!(work.releases.len(), 2, "one for each propagation window not released yet");
        assert!(work.releases.iter().all(|release: &Release| release.readers.len() == 1), "to its one child");
        work.spawns.clear();
        drain(&mut work);
        drop(reader);
    }

    #[test]
    fn a_start_its_parents_failure_prevents_leaves_no_last_run_only_where_no_stamp_would_ask_for_it_again() {
        let input: SourceHandle<u32> = crate::engine::fixtures::source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) =
            crate::engine::fixtures::reader_of(&input);
        let (input_node, node): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        input_node.visible_state().fail(Failure::new("parent", SITE));
        assert!(input_node.stabilize().is_some());
        let scope: Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        // The entry its creation left, a first run's, goes: the node stands for one that has run.
        node.scheduling().lock().body_run_state().entries = Default::default();
        // (what the entry the run takes is due for, whether it takes over a superseded run) -> whether the last run
        // is forgotten
        for (due, takes_over, forgotten) in [
            (RunReason::empty(), false, false),
            (RunReason::CUT_RERUN, false, false),
            (RunReason::CUT_RERUN, true, true),
            (RunReason::REFLOW, false, true),
            (RunReason::FORCE, false, true),
        ] {
            let ran: Stamp = ids::next_stamp();
            let window: Arc<crate::engine::graph::propagation_window::PropagationWindow> =
                crate::engine::graph::propagation_window::PropagationWindow::root(&scope);
            window.open_token();
            let mut entry: OpenEntry = OpenEntry::new(window.clone());
            entry.due = due | RunReason::RUNNABLE;
            {
                let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
                sched.body_run_state().ran_at = ran;
                let id: PropagationWindowId = entry.window.id;
                sched.body_run_state().entries.get_or_insert_with(id, || entry);
                if takes_over {
                    window.open_token();
                    sched.body_run_state().handover.push(ServedPropagationWindow {
                        window: window.clone(),
                        writers: crate::engine::graph::sets::WriterSet::new(),
                        tokens: 1,
                        released: false,
                        carry: Stamp::NONE,
                        children_counted: true,
                    });
                }
            }
            let control: Arc<RunControl> = Arc::new(RunControl::new(Arc::downgrade(&node), None, scope.clone()));
            let mut work: AfterUnlock = AfterUnlock::default();
            let closes: PropagationWindowTokens =
                start_run(&node, &control, &mut || unreachable!("a failing node's body started"), &mut work);
            closes.close();
            let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
            let failed: bool = node.visible_state().inherits_a_failure();
            assert!(failed && sched.body_run_state().run_in_flight.is_none(), "{due:?}");
            assert_eq!(sched.body_run_state().ran_at == ran, !forgotten, "{due:?} {takes_over}");
        }
    }

    /// A run slot of `node` with the id `id`, serving one propagation window per `(released, tokens)`; its control is
    /// returned too.
    fn slot_of(node: &NodeRef, id: RunId, served: &[(bool, u32)]) -> (RunSlot, Arc<RunControl>) {
        let scope: Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        let control: Arc<RunControl> = Arc::new(RunControl::new(Arc::downgrade(node), None, scope.clone()));
        let mut list: ServedList = ServedList::new();
        for &(released, tokens) in served {
            // An unreleased obligation holds a token.
            let tokens: u32 = if released { tokens } else { tokens.max(1) };
            let window: Arc<crate::engine::graph::propagation_window::PropagationWindow> =
                crate::engine::graph::propagation_window::PropagationWindow::root(&scope);
            for _ in 0..tokens {
                window.open_token();
            }
            list.push(ServedPropagationWindow {
                window,
                writers: crate::engine::graph::sets::WriterSet::new(),
                tokens,
                released,
                carry: Stamp::NONE,
                children_counted: true,
            });
        }
        (RunSlot::new(id, control.clone(), list, false), control)
    }

    /// A poll that ended as `outcome` says and gave nothing else.
    fn polled(outcome: PollOutcome) -> PolledBody {
        PolledBody {
            batch: Batch::default(),
            outcome,
            newest: Stamp::NONE,
            own_value: false,
            since: Stamp::NONE,
            opened: Vec::new(),
        }
    }

    /// Takes `node`'s run out and closes the tokens it serves.
    fn close_run(node: &NodeRef) {
        let slot: Option<RunSlot> = node.scheduling().lock().body_run_state().run_in_flight.take();
        for record in slot.into_iter().flat_map(|slot: RunSlot| slot.served) {
            record.window.close_tokens(record.tokens as usize);
        }
    }

    #[test]
    fn a_first_poll_ends_its_run_in_one_section_only_if_nothing_else_must_deliver_it() {
        let node: NodeRef =
            crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
        let stamp: Stamp = ids::next_stamp();
        // (the slot's run id, restarting, cancelled, an item's stamp, a propagation window released already) -> ended
        // here
        let table: [(RunId, bool, bool, Stamp, bool, bool); 8] = [
            (RunId::NONE, false, false, Stamp::NONE, false, true),
            (RunId::FIRST, false, false, Stamp::NONE, false, false),
            (RunId::NONE, true, false, Stamp::NONE, false, false),
            (RunId::NONE, false, true, Stamp::NONE, false, false),
            (RunId::NONE, false, false, stamp, true, false),
            (RunId::NONE, false, false, stamp, false, true),
            (RunId::NONE, false, false, Stamp::NONE, true, true),
            (RunId::NONE, true, true, stamp, true, false),
        ];
        for (id, restart, cancelled, own, released, ends) in table {
            let (mut slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, id, &[(released, 1), (false, 0)]);
            slot.restart = restart;
            if cancelled {
                control.cancel();
            }
            node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
            let ended: Option<PropagationWindowTokens> =
                end_first_poll(&node, &control, (own, Stamp::NONE), &mut AfterUnlock::default());
            let case: String = format!("{id:?} {restart} {cancelled} {own:?} {released}");
            assert_eq!(ended.is_some(), ends, "{case}");
            assert_eq!(node.scheduling().lock().body_run_state().run_in_flight.is_none(), ends, "{case}");
            if let Some(tokens) = ended {
                tokens.close();
            }
            close_run(&node);
        }
    }

    #[test]
    fn a_published_first_item_raises_the_carry_of_the_unreleased_propagation_windows_of_its_own_run_only() {
        let node: NodeRef =
            crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
        let stamp: Stamp = ids::next_stamp();
        let (slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, RunId::FIRST, &[(false, 0), (true, 0)]);
        node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
        carry_published(&node, &control, stamp);
        let carries = || -> Vec<Stamp> {
            node.scheduling()
                .lock()
                .body_run_state()
                .run_in_flight
                .as_ref()
                .expect("run")
                .served
                .iter()
                .map(|r: &ServedPropagationWindow| r.carry)
                .collect()
        };
        assert_eq!(carries(), [Stamp::NONE, Stamp::NONE], "another run's item changes nothing");
        node.scheduling().lock().body_run_state().run_in_flight.as_mut().expect("run").id = RunId::NONE;
        carry_published(&node, &control, stamp);
        assert_eq!(
            carries(),
            [stamp, Stamp::NONE],
            "the unreleased propagation window carries it, the released one not"
        );
        close_run(&node);
    }

    #[test]
    fn an_input_that_waited_for_a_protected_run_supersedes_it_once_a_poll_that_emitted_has_released() {
        let node: NodeRef =
            crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
        let scope: Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        let ran: Stamp = ids::next_stamp();
        // (what the entry ready is due for, the slot's run id, restarting, protected) -> superseded
        let table: [(Option<RunReason>, RunId, bool, bool, bool); 7] = [
            (Some(RunReason::RUNNABLE | RunReason::FIRST), RunId::NONE, false, true, true),
            (Some(RunReason::RUNNABLE), RunId::NONE, false, true, true),
            (Some(RunReason::RUNNABLE | RunReason::REFLOW), RunId::NONE, false, true, false),
            (Some(RunReason::FIRST), RunId::NONE, false, true, false),
            (None, RunId::NONE, false, true, false),
            (Some(RunReason::RUNNABLE | RunReason::FIRST), RunId::NONE, true, true, false),
            (Some(RunReason::RUNNABLE | RunReason::FIRST), RunId::NONE, false, false, false),
        ];
        for (due, id, restart, protected, superseded) in table {
            let (mut slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, id, &[(false, 0)]);
            (slot.restart, slot.protected) = (restart, protected);
            {
                let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
                sched.body_run_state().ran_at = ran;
                sched.body_run_state().run_in_flight = Some(slot);
                if let Some(due) = due {
                    let mut entry: OpenEntry =
                        OpenEntry::new(crate::engine::graph::propagation_window::PropagationWindow::root(&scope));
                    entry.due = due;
                    let window: PropagationWindowId = entry.window.id;
                    sched.body_run_state().entries.get_or_insert_with(window, || entry);
                }
            }
            let mut work: AfterUnlock = AfterUnlock::default();
            protection_ends(&node, &mut node.scheduling().lock(), control.id(), &mut work);
            drain(&mut work);
            let sched: SchedulingLockGuard<'_> = node.scheduling().lock();
            let slot: &RunSlot = sched.run_slot().expect("run");
            let case: String = format!("{due:?} {restart} {protected}");
            assert_eq!(slot.restart, restart || superseded, "{case}");
            assert!(!slot.protected, "the poll ended the protection: {case}");
            drop(sched);
            close_run(&node);
            node.scheduling().lock().body_run_state().entries = Default::default();
        }
        // Another run's poll leaves this one protected.
        let (mut slot, _): (RunSlot, Arc<RunControl>) = slot_of(&node, RunId::FIRST, &[(false, 0)]);
        slot.protected = true;
        node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
        let (_, other): (RunSlot, Arc<RunControl>) = slot_of(&node, RunId::NONE, &[]);
        let mut work: AfterUnlock = AfterUnlock::default();
        protection_ends(&node, &mut node.scheduling().lock(), other.id(), &mut work);
        drain(&mut work);
        assert!(node.scheduling().lock().body_run_state().run_in_flight.as_ref().expect("run").protected);
        close_run(&node);
    }

    #[test]
    fn a_run_that_ends_queues_a_follow_up_only_where_an_entry_is_ready_and_none_waits() {
        let scope: Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        let entry = |due: RunReason, waiting: bool| -> OpenEntry {
            let mut entry: OpenEntry =
                OpenEntry::new(crate::engine::graph::propagation_window::PropagationWindow::root(&scope));
            entry.due = due;
            if waiting {
                entry.owed_releases.add(0);
            }
            entry
        };
        // (whole batches, entries, already queued, a ghost, how it ends) -> a follow-up run is queued
        let table: [(bool, Vec<OpenEntry>, bool, bool, RunEnd, bool); 8] = [
            (false, vec![entry(RunReason::RUNNABLE, false)], false, false, RunEnd::Finished, true),
            (false, vec![], false, false, RunEnd::Finished, false),
            (false, vec![entry(RunReason::RUNNABLE, false)], false, false, RunEnd::Shutdown, false),
            (false, vec![entry(RunReason::RUNNABLE, false)], true, false, RunEnd::Finished, false),
            (false, vec![entry(RunReason::RUNNABLE, false)], false, true, RunEnd::Finished, false),
            (true, vec![entry(RunReason::RUNNABLE, false)], false, false, RunEnd::Finished, true),
            (
                true,
                vec![entry(RunReason::RUNNABLE, false), entry(RunReason::empty(), true)],
                false,
                false,
                RunEnd::Finished,
                false,
            ),
            (false, vec![entry(RunReason::FIRST, false)], false, false, RunEnd::Finished, false),
        ];
        for (whole, entries, queued, ghost, end, follows) in table {
            let shape: Policies =
                if whole { Policies::new().batches(crate::api::options::batches::WHOLE) } else { Policies::new() };
            let node: NodeRef = crate::expand::create::node_with_body_and_no_code(&SITE, &[], shape).node.erased();
            node.visible_state().phase.store(phase::PENDING, Ordering::SeqCst);
            if ghost {
                node.visible_state().phase.fetch_or(phase::GHOST, Ordering::SeqCst);
            }
            let mut work: AfterUnlock = AfterUnlock::default();
            {
                let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
                sched.queued = queued;
                for entry in entries {
                    let window: PropagationWindowId = entry.window.id;
                    sched.body_run_state().entries.get_or_insert_with(window, || entry);
                }
                drop(end_unsuperseded(
                    &node,
                    &mut sched,
                    slot_of(&node, RunId::NONE, &[]).0,
                    (Stamp::NONE, Stamp::NONE),
                    end,
                    &mut work,
                ));
            }
            let case: String = format!("{whole} {queued} {ghost} {}", end == RunEnd::Finished);
            assert_eq!(work.spawns.len(), usize::from(follows), "{case}");
            work.spawns.clear();
            drain(&mut work);
            node.scheduling().lock().body_run_state().entries = Default::default();
        }
    }

    #[test]
    fn a_run_its_node_has_moved_past_ends_with_its_node_still_pending() {
        // the node's run id, as the first run ends -> its pending ended
        for (runs, ended) in [(RunId::NONE, true), (RunId::FIRST, false)] {
            let node: NodeRef =
                crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
            node.visible_state().phase.store(phase::PENDING, Ordering::SeqCst);
            node.scheduling().current_run.store(runs, Ordering::SeqCst);
            let mut work: AfterUnlock = AfterUnlock::default();
            let (slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, RunId::NONE, &[]);
            node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
            let tokens: Option<PropagationWindowTokens> =
                end_first_poll(&node, &control, (Stamp::NONE, Stamp::NONE), &mut work);
            tokens.expect("nothing superseded it").close();
            assert_eq!(node.visible_state().phase() & phase::PENDING == 0, ended, "{runs:?}");
            let shown: bool = node.visible_state().phase() & phase::STABILIZED_PENDING != 0;
            assert!(!shown, "a pending it leaves passes until the next run decides: {runs:?}");
        }
    }

    #[test]
    fn a_run_superseded_within_its_first_poll_stabilizes_nothing_until_its_successor_decides() {
        // Superseded by new input, which restarts it, or replaced by a keyed refresh, which moves its node's run id
        // past it while it polls and cancels it after (spec §7.3 item 4, §8).
        for (restart, suspends) in [(true, false), (true, true), (false, false), (false, true)] {
            let node: NodeRef =
                crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
            node.visible_state().fail(Failure::new("the run before", SITE));
            assert!(node.stabilize().is_some() && node.visible_state().state() == State::Failed);
            let (mut slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, RunId::NONE, &[(false, 0)]);
            slot.restart = restart;
            node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
            node.visible_state().begin_run();
            if !restart {
                node.scheduling().current_run.store(RunId::FIRST, Ordering::SeqCst);
            }
            let stabilizes: tokio::sync::watch::Receiver<ChangeSeq> = stabilizations(node.as_node());
            // The step a successor starts in is not carried out.
            node.scheduling().lock().queued = true;
            let mut work: AfterUnlock = AfterUnlock::default();
            let outcome: PollOutcome =
                if suspends { PollOutcome::Suspended { emitted: false } } else { PollOutcome::Ended };
            after_poll(&node, &control, polled(outcome), &mut work).close();
            assert_eq!(node.visible_state().state(), State::Failed, "restart: {restart}, suspends: {suspends}");
            assert!(node.visible_state().stabilized_error().is_some(), "the error stands until the next success");
            assert_eq!(node.stabilize(), Stamp::NONE, "another step's release stabilized a passing `Pending`");
            assert_eq!(*stabilizes.borrow(), 0, "its end stabilized something");
            // Its successor suspends, then lands its item.
            node.visible_state().begin_run();
            node.visible_state().show_pending();
            assert!(node.stabilize().is_some() && node.visible_state().state() == State::Pending);
            node.visible_state().succeed(phase::PENDING);
            assert!(node.stabilize().is_some() && node.visible_state().state() == State::Ready);
            assert!(node.visible_state().stabilized_error().is_none());
            // A run left suspended is finalized by its task, which this has none of.
            close_run(&node);
            let handover: ServedList = std::mem::take(&mut node.scheduling().lock().body_run_state().handover);
            for record in handover {
                record.window.close_tokens(record.tokens as usize);
            }
        }
    }

    #[test]
    fn a_superseded_run_hands_on_the_writers_of_the_input_that_waited_for_it() {
        use crate::engine::graph::ids::WriterId;
        use crate::engine::graph::propagation_window::PropagationWindow;
        use crate::engine::graph::sets::WriterSet;
        let node: NodeRef =
            crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
        let (mut slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, RunId::NONE, &[(true, 0)]);
        slot.restart = true;
        control.set_first_release_done();
        let served: Arc<PropagationWindow> = slot.served[0].window.clone();
        let (settled, elsewhere): (Arc<PropagationWindow>, Arc<PropagationWindow>) =
            (PropagationWindow::root(&served.scope), a_window());
        let writers: [WriterId; 3] = [1, 2, 3].map(WriterId::lineage);
        // The first came in the window the run serves, and folds into the second.
        for (window, writer) in [&served, &settled, &elsewhere].into_iter().zip(writers) {
            slot.keep_waiting_input(WaitingInput {
                window: window.clone(),
                writers: WriterSet::new().with(Some(writer)),
                newest: ids::next_stamp(),
                due: RunReason::REFLOW,
            });
        }
        node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
        // The step its successor starts in is not carried out.
        node.scheduling().lock().queued = true;
        finalize(&node, &control, RunEnd::Finished, &mut AfterUnlock::default()).close();
        let handover: ServedList = std::mem::take(&mut node.scheduling().lock().body_run_state().handover);
        assert_eq!(handover.len(), 3, "one record for each propagation window");
        for (record, (window, kept)) in handover.iter().zip([
            (&served, [true, true, false]),
            (&settled, [true, true, false]),
            (&elsewhere, [false, false, true]),
        ]) {
            assert!(Arc::ptr_eq(&record.window, window));
            assert_eq!(
                writers.map(|writer: WriterId| record.writers.contains(writer)),
                kept,
                "the writers of its scope"
            );
            assert!(record.released && record.tokens == 0, "it was released as the input settled");
        }
    }

    /// An async source with a block that nothing starts, and the runtime that would.
    fn fed_by_an_unstarted_block() -> (tokio::runtime::Runtime, SourceHandle<u32>) {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        // Nothing polls the runtime, so no block starts.
        let fed: SourceHandle<u32> = {
            let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
            crate::expand::create::source_async(
                &SITE,
                &Captured::default(),
                0,
                std::future::pending::<u32>(),
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            )
        };
        (runtime, fed)
    }

    fn a_window() -> Arc<crate::engine::graph::propagation_window::PropagationWindow> {
        crate::engine::graph::propagation_window::PropagationWindow::root(&crate::engine::graph::scope::Scope::new())
    }

    /// Brings `node`'s next block, as a keyed refresh does; the one it replaces stops.
    fn bring_the_next_block(node: &NodeRef) {
        let node: TypedNodeRef<u32> = typed(node).expect("a node of `u32`");
        let next: CurrentBlock<u32> = CurrentBlock::brought(BlockCode::Async(Box::pin(std::future::pending())), None);
        let block: &AsyncBlock<u32> = node.async_block().expect("an async source");
        drop(block.replace_code(node.as_node(), next, &mut DroppedLoads::default()).stop());
    }

    /// The propagation windows the block of `node` leaves alone as it starts, for a block that has yet to.
    fn left_alone_by_the_next_start(node: &NodeRef) -> usize {
        let node: TypedNodeRef<u32> = typed(node).expect("a node of `u32`");
        let started: Option<StartedRun<u32>> = node.start();
        let started: StartedRun<u32> = started.expect("a block that has yet to start");
        assert_eq!(started.id, node.as_node().scheduling().current_run.load(Ordering::SeqCst));
        started.left_alone.len()
    }

    #[test]
    fn what_a_block_leaves_alone_goes_with_it() {
        let (_runtime, fed): (tokio::runtime::Runtime, SourceHandle<u32>) = fed_by_an_unstarted_block();
        let node: NodeRef = fed.node.erased();
        let current = || -> RunId { node.scheduling().current_run.load(Ordering::SeqCst) };
        assert!(node.refused_block_leaves_alone(current(), &a_window()));
        assert!(node.refused_block_leaves_alone(current(), &a_window()), "a block refused twice leaves both alone");
        // A keyed refresh replaced the block that was refused before it started: the next one leaves nothing alone.
        bring_the_next_block(&node);
        assert_eq!(left_alone_by_the_next_start(&node), 0, "the next block would drop the writes its lineage made");
        // A write took the place of the next one refused, and a refresh the write's.
        bring_the_next_block(&node);
        assert!(node.refused_block_leaves_alone(current(), &a_window()));
        fed.set(3);
        assert!(!node.has_unstarted_block() && !node.refused_block_leaves_alone(current(), &a_window()));
        bring_the_next_block(&node);
        assert_eq!(left_alone_by_the_next_start(&node), 0, "what a write overtook is no later block's");
        // The block refused takes them itself.
        bring_the_next_block(&node);
        assert!(node.refused_block_leaves_alone(current(), &a_window()));
        assert_eq!(left_alone_by_the_next_start(&node), 1);
    }

    #[test]
    fn a_cut_rerun_that_comes_once_its_block_was_replaced_starts_nothing_and_leaves_nothing() {
        let (_runtime, fed): (tokio::runtime::Runtime, SourceHandle<u32>) = fed_by_an_unstarted_block();
        let node: NodeRef = fed.node.erased();
        let cut_in: Arc<crate::engine::graph::propagation_window::PropagationWindow> = a_window();
        let rerun = |run_at_cut: RunId| -> crate::engine::protocol::propagate::CutRerun {
            node.scheduling().lock().cut_reruns_owed.note_cut();
            crate::engine::protocol::propagate::CutRerun {
                node: Arc::downgrade(&node),
                window: Arc::downgrade(&cut_in),
                writers: crate::engine::graph::sets::WriterSet::default(),
                run_at_cut,
                reasons_outlasting_a_failure: RunReason::empty(),
            }
        };
        let current = || -> RunId { node.scheduling().current_run.load(Ordering::SeqCst) };
        let refused: RunId = current();
        // A keyed refresh has brought the next block, which has not started, by the time the window the first was
        // refused in settles.
        bring_the_next_block(&node);
        crate::engine::protocol::propagate::rerun_cut(rerun(refused));
        assert_eq!(left_alone_by_the_next_start(&node), 0, "the refresh's block would drop its writes");
        // It has started since it was refused itself: a block runs once.
        assert!(!node.refused_block_leaves_alone(current(), &cut_in), "a started block had a rerun");
        // A block refused, and not started, has its rerun.
        bring_the_next_block(&node);
        crate::engine::protocol::propagate::rerun_cut(rerun(current()));
        assert_eq!(left_alone_by_the_next_start(&node), 1);
    }

    #[test]
    fn a_panic_fails_the_node_only_if_its_run_is_the_current_one() {
        // (cancelled, a ghost, the node's run count, the slot's run id) -> failed; the run's own id is the first
        let table: [(bool, bool, RunId, RunId, bool); 5] = [
            (false, false, RunId::NONE, RunId::NONE, true),
            (true, false, RunId::NONE, RunId::NONE, false),
            (false, true, RunId::NONE, RunId::NONE, false),
            (false, false, RunId::FIRST, RunId::NONE, false),
            (false, false, RunId::NONE, RunId::FIRST, false),
        ];
        for (cancelled, ghost, runs, slot_id, fails) in table {
            let node: NodeRef =
                crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
            let (slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, slot_id, &[(true, 0)]);
            if cancelled {
                control.cancel();
            }
            if ghost {
                node.visible_state().phase.fetch_or(phase::GHOST, Ordering::SeqCst);
            }
            node.scheduling().current_run.store(runs, Ordering::SeqCst);
            node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
            let outcome: PollOutcome = end_by_panic(&node, &control, "boom");
            let failed: bool = matches!(outcome, PollOutcome::Failed);
            after_poll(&node, &control, polled(outcome), &mut AfterUnlock::default()).close();
            let case: String = format!("{cancelled} {ghost} {runs:?} {slot_id:?}");
            assert_eq!((failed, node.visible_state().phase() & phase::FAILED != 0), (fails, fails), "{case}");
            node.scheduling().lock().body_run_state().run_in_flight = None;
        }
    }

    #[test]
    fn a_suspending_run_shows_its_pending_only_while_it_is_the_one_in_its_nodes_slot() {
        for (slot_id, shown) in [(RunId::NONE, true), (RunId::FIRST, false)] {
            let node: NodeRef =
                crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new()).node.erased();
            let (slot, control): (RunSlot, Arc<RunControl>) = slot_of(&node, slot_id, &[(true, 0)]);
            node.visible_state().phase.store(phase::PENDING, Ordering::SeqCst);
            node.scheduling().lock().body_run_state().run_in_flight = Some(slot);
            after_poll(&node, &control, polled(PollOutcome::Suspended { emitted: false }), &mut AfterUnlock::default())
                .close();
            assert_eq!(node.visible_state().phase() & phase::STABILIZED_PENDING != 0, shown, "{slot_id:?}");
            node.scheduling().lock().body_run_state().run_in_flight = None;
        }
    }

    #[test]
    fn a_node_support_let_go_of_declines_its_next_start_and_runs_once_held_again() {
        // Whether a write asks for a run once support let go of the node, before an anchor returns above it.
        for written in [false, true] {
            let runtime: tokio::runtime::Runtime =
                tokio::runtime::Builder::new_current_thread().build().expect("a runtime");
            runtime.block_on(async {
                let runs: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
                let rates: SourceHandle<u32> = crate::engine::fixtures::source();
                let price: SourceHandle<u32> = crate::engine::fixtures::source().scoped();
                let reader: DerivedHandle<u32> = {
                    let runs: Arc<AtomicUsize> = runs.clone();
                    derived(
                        &SITE,
                        &[node_handle_of(&price), node_handle_of(&rates)],
                        &Captured::default(),
                        0,
                        move || runs.fetch_add(1, Ordering::SeqCst) as u32,
                        Options::new(Policies::new()),
                        |_: DefaultComparator<u32>| None,
                    )
                };
                crate::api::free::flush().await;
                assert_eq!(runs.load(Ordering::SeqCst), 1);
                // As the task ending its run holds it, and `price` as its child does.
                let task: NodeRef = reader.node.erased();
                let above: NodeRef = price.node.erased();
                drop((reader, price));
                assert!(!support::counts::is_held(task.lifetime()));
                if written {
                    rates.set(1);
                    crate::api::free::flush().await;
                    assert_eq!(runs.load(Ordering::SeqCst), 1, "it ran though nothing held it");
                }
                support::rise::add_anchors(above.lifetime(), 1, || above.clone());
                assert!(support::counts::is_held(task.lifetime()));
                crate::api::free::flush().await;
                assert_eq!(runs.load(Ordering::SeqCst), 1 + usize::from(written), "it owes the run it declined");
                above.lifetime().anchors.fetch_sub(1, Ordering::SeqCst);
                support::counts::note_last_anchor_fell(above);
                let freed: crate::engine::graph::node::WeakNodeRef = Arc::downgrade(&task);
                drop(task);
                assert!(freed.upgrade().is_none());
            });
        }
    }
}
