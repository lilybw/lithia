// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A run's life: start, each poll's delivery and release, supersession, the end, and retirement (spec §7.3, §8).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Failure;
use crate::engine::diag;
use crate::engine::graph::epoch::{Epochs, Tokens};
use crate::engine::graph::header::{Header, Kind, phase};
use crate::engine::graph::ids;
use crate::engine::graph::ids::{EpochId, NodeId, RunId, Stamp};
use crate::engine::graph::lineage::{Lineage, Places};
use crate::engine::graph::node::{Children, NodeRef};
use crate::engine::graph::sched::entries::{Entry, RunReason};
use crate::engine::graph::sched::run_slot::{RunSlot, Served, ServedList, merge_served};
use crate::engine::graph::sched::{CreatorState, RunSchedule, Sched, SchedGuard};
use crate::engine::protocol::after_unlock::{AfterUnlock, Release, drain, drain_deferred, release_or_fold, wake_gated};
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::deliver::{ServedEpochs, deliver_children, deliver_into, deliver_outside_deferred};
use crate::engine::protocol::link::{Standing, standing};
use crate::engine::protocol::propagate::{
    Causes, entry_carry, fail_by_parents, parent_failures, settle, whole_epochs_wait,
};
use crate::engine::run::control::RunControl;
use crate::engine::sync::MutexGuard;

/// Starts a queued run: takes over the runnable entries and the handover (spec §7.3 item 1).
/// Returns whether it started, and tokens for the caller to close.
pub(crate) fn start_run(node: &NodeRef, shared: &Arc<RunControl>) -> (bool, Tokens) {
    let header: &Header = node.header();
    let mut work: AfterUnlock = AfterUnlock::default();
    let creator: Option<NodeRef> = header.creator().and_then(|_: NodeId| header.holder());
    // Epochs a cut rerun read its writes from, dropped once the lock is released.
    let mut suppress_from: Epochs = Vec::new();
    let mut too_fast: Option<u64> = None;
    // An async source's start is decided under its write lock too: a write that stops the block lands before it, and
    // the start finds the block stopped, or after its `Pending`, which the write's success clears (spec §7.3 item 5).
    let write: Option<MutexGuard<'_, ()>> = (header.kind == Kind::AsyncSource).then(|| header.write.lock());
    let started: bool = {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        sched.queued = false;
        let standing: Standing = if sched.body_run_state().run.is_some() || header.creator().is_none() {
            Standing::Free
        } else {
            standing(node, creator.as_ref())
        };
        let started: bool = if sched.body_run_state().run.is_some() || whole_epochs_wait(header, sched) {
            // A `batches: WHOLE` node framed again meanwhile starts once that epoch is ready too.
            false
        } else if standing == Standing::Gated {
            // Its creator decides it first: it starts again once the creator has moved on.
            false
        } else {
            let protected: bool = !sched.body_run_state().handover.is_empty();
            let mut served: ServedList = std::mem::take(&mut sched.body_run_state().handover);
            sched.body_run_state().entries.take_where(
                |entry: &Entry| entry.is_ready(),
                |entry: Entry| {
                    let record: Served = Served {
                        carry: entry_carry(header, &entry),
                        epoch: entry.epoch,
                        writers: entry.writers,
                        tokens: 1,
                        released: false,
                        framed: entry.framed,
                    };
                    merge_served(&mut served, record);
                },
            );
            let killed: bool =
                header.kind == Kind::AsyncSource && header.runs.load(Ordering::SeqCst) != shared.expected();
            let failing: Option<Causes> = if !served.is_empty() && !header.is_ghost() && !killed {
                parent_failures(node, header.shape.resilience)
            } else {
                None
            };
            // Let go of by its creator, with nothing left that can reach it: it is being freed, and
            // only this task keeps it alive for now (spec §7.2, Creator order).
            let orphaned: bool = standing == Standing::Free
                && header.creator().is_some()
                && header.lifetime.anchors.load(Ordering::SeqCst) == 0
                && header.lifetime.captured.load(Ordering::SeqCst) == 0
                && sched.subscribers.is_empty();
            if served.is_empty() {
                false
            } else if header.is_ghost() || killed || orphaned {
                close_served(node, sched, served, &mut work);
                false
            } else if let Some(causes) = failing {
                // Decided before a parent failed: the node fails instead, as `decide` would now.
                fail_by_parents(header, sched, causes, &mut work);
                close_served(node, sched, served, &mut work);
                false
            } else {
                sched.body_run_state().ran_at = ids::now();
                sched.body_run_state().whole_deferred = 0;
                let id: RunId = if header.kind == Kind::AsyncSource {
                    shared.expected()
                } else {
                    header.runs.advance(Ordering::SeqCst)
                };
                shared.set_id(id);
                shared.set_scope(&served[0].epoch.scope);
                if sched.creations.as_deref().is_some_and(|creations: &CreatorState| !creations.suppress_in.is_empty())
                {
                    // What the lineage wrote there by now: a run cut by a write from its own task
                    // may record its earlier writes only after the cut (spec §7.4, Case AA).
                    suppress_from = std::mem::take(&mut sched.creations_mut().suppress_in);
                    let mut suppress: Vec<NodeId> = Vec::new();
                    for epoch in &suppress_from {
                        for written in epoch.written_by(header.writer) {
                            if !suppress.contains(&written) {
                                suppress.push(written);
                            }
                        }
                    }
                    shared.set_suppress(suppress);
                }
                header.begin_run();
                too_fast = sched.body_run_state().rate.count();
                sched.failed_by_parents = false;
                sched.body_run_state().run =
                    Some(RunSlot { id, shared: shared.clone(), served, restart: false, protected });
                work.take_generation(sched);
                true
            }
        };
        wake_gated(sched, &mut work);
        started
    };
    drop(write);
    drop(creator);
    drop(suppress_from);
    if let Some(observed) = too_fast {
        diag::rerun_too_fast(header.site, observed);
    }
    (started, drain_deferred(work))
}

/// Releases unreleased records unchanged and closes their tokens; `sched` is the node's, locked.
pub(super) fn close_served(node: &NodeRef, sched: &mut Sched, served: ServedList, work: &mut AfterUnlock) {
    let mut released: usize = 0;
    // A node stabilizes a changed state or error through the releases (spec §7.6, State and error stamps).
    let stabilized: Stamp = node.header().stabilize();
    work.stabilized(node.header(), stabilized);
    for mut record in served {
        if !record.released {
            released += 1;
            record.carry = record.carry.max(stabilized);
            work.release(Release::unaddressed(node, &record));
        }
        if record.tokens > 0 {
            work.closes.add(record.epoch.clone(), record.tokens);
        }
    }
    address_releases(sched, work, released);
}

/// Gives the last `count` releases in `work`, gathered under the lock of `sched`'s node, that
/// node's live subscribers: the children those obligations counted (spec §11.4, step 4).
pub(super) fn address_releases(sched: &mut Sched, work: &mut AfterUnlock, count: usize) {
    if count == 0 {
        return;
    }
    let mut children: Children = sched.children();
    let first: usize = work.releases.len() - count;
    for (at, release) in work.releases[first..].iter_mut().enumerate() {
        release.children = if at + 1 == count { std::mem::take(&mut children) } else { children.clone() };
    }
}

/// How a run's poll ended.
pub(crate) enum PollOutcome {
    /// The body returned.
    Ended,
    /// The body yielded and is rescheduled.
    Yielded,
    /// The body awaits something else.
    Suspended,
    /// The body panicked.
    Panicked(String),
}

/// Delivers a poll's batch and, at the first yield or suspension, releases the children.
/// Returns tokens for the caller to close once it holds no strong reference to the node.
pub(crate) fn after_poll(
    node: &NodeRef,
    shared: &Arc<RunControl>,
    batch: Batch,
    outcome: &PollOutcome,
    own_stamp: Stamp,
) -> Tokens {
    let header: &Header = node.header();
    debug_assert!(
        shared.id() <= header.runs.load(Ordering::Relaxed),
        "lithia: a run's id is ahead of its node's count"
    );
    let mut failed: bool = false;
    if let PollOutcome::Panicked(message) = outcome {
        // The node fails, and its children as their resilience says (spec §9.1, §9.2).
        diag::run_panicked(header.site, message);
        // Only the current run fails the node, as only it publishes: writes and run starts are held off.
        let _write: MutexGuard<'_, ()> = header.write.lock();
        let guard: SchedGuard<'_> = header.lock_sched();
        let current: bool = !shared.is_cancelled()
            && !header.is_ghost()
            && header.runs.load(Ordering::SeqCst) == shared.id()
            && guard.run_slot().is_some_and(|slot: &RunSlot| slot.id == shared.id());
        if current {
            header.fail(Failure::new(message.clone(), *header.site));
            failed = true;
        }
    }
    let first: bool = !shared.first_done();
    let snapshot: Option<(ServedEpochs, ServedEpochs, bool, Stamp, bool)> = {
        let guard: SchedGuard<'_> = header.lock_sched();
        match guard.run_slot() {
            Some(slot) if slot.id == shared.id() => {
                // A run's passing `Pending` is no state unless the poll leaves the run suspended or between items,
                // which only the current run shows (spec §7.6).
                if matches!(outcome, PollOutcome::Yielded | PollOutcome::Suspended) {
                    header.show_pending();
                }
                // A node stabilizes a changed state or error with its release, or through child epochs after its first
                // poll; a run that fails after releasing its epochs reaches its children through child epochs (spec
                // §9.2).
                let stabilized: Stamp = header.stabilize();
                let stabilizes: bool = (failed || stabilized.is_some()) && !first;
                // The served epochs are copied only when there is something to deliver into them.
                let delivers: bool = !batch.is_empty() || (!first && (own_stamp.is_some() || stabilizes));
                let served: ServedEpochs = if delivers {
                    slot.served.iter().map(|s: &Served| (s.epoch.clone(), s.writers.clone())).collect()
                } else {
                    Vec::new()
                };
                // A first item's epochs an earlier run released already; usually none.
                let released: ServedEpochs = if first && own_stamp.is_some() {
                    slot.served
                        .iter()
                        .filter(|s: &&Served| s.released)
                        .map(|s: &Served| (s.epoch.clone(), s.writers.clone()))
                        .collect()
                } else {
                    Vec::new()
                };
                Some((served, released, slot.restart || shared.is_cancelled(), stabilized, stabilizes))
            }
            _ => None,
        }
    };
    let Some((served, released, cancelled, stabilized, stabilizes)) = snapshot else {
        // The run was torn down meanwhile; its writes are applied and still propagate, and what it changed is
        // stabilized.
        if header.stabilize().is_some() {
            header.stamps.wake();
        }
        return deliver_outside_deferred(batch, &shared.scope());
    };
    if stabilized.is_some() {
        header.stamps.wake();
    }
    let mut pending: Tokens = Tokens::new();
    if first {
        shared.set_first_done();
        deliver_into(batch, &served, Some(header.writer), None);
        if !released.is_empty() {
            // A published item reaches the children of epochs released already as a later item does.
            pending.append(deliver_children(node, &released, Batch::default(), own_stamp, false));
        }
    } else {
        // A published item is delivered even if the run was superseded since it published.
        pending.append(deliver_children(node, &served, batch, own_stamp.max(stabilized), stabilizes));
    }
    // An item ends a run's protection whether it yields or publishes a suspending poll's emits
    // (spec §3.7 rule 2, §7.3 item 4).
    let published: bool =
        matches!(outcome, PollOutcome::Yielded) || (matches!(outcome, PollOutcome::Suspended) && own_stamp.is_some());
    if published && !cancelled {
        protect_ends(node, shared);
    }
    let closes_tokens: bool = !matches!(outcome, PollOutcome::Yielded);
    if cancelled {
        if first && own_stamp.is_some() {
            carry_published(node, shared, own_stamp);
        }
        if !matches!(outcome, PollOutcome::Yielded | PollOutcome::Suspended) {
            pending.append(finalize(node, shared, RunEnd::Finished));
        }
        return pending;
    }
    let mut work: AfterUnlock = AfterUnlock::default();
    {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        let mut released: usize = 0;
        let RunSchedule { run, entries, .. } = sched.body_run_state();
        if let Some(slot) = run.as_mut().filter(|slot: &&mut RunSlot| slot.id == shared.id()) {
            for record in slot.served.iter_mut() {
                if first && !record.released {
                    record.released = true;
                    record.carry = record.carry.max(own_stamp).max(stabilized);
                    released += usize::from(release_or_fold(entries, node, record, &mut work));
                }
                if closes_tokens && record.tokens > 0 {
                    work.closes.add(record.epoch.clone(), record.tokens);
                    record.tokens = 0;
                }
            }
        }
        address_releases(sched, &mut work, released);
    }
    pending.append(drain_deferred(work));
    if matches!(outcome, PollOutcome::Ended | PollOutcome::Panicked(_)) {
        pending.append(finalize(node, shared, RunEnd::Finished));
    }
    pending
}

/// Ends, in one section, a run whose first poll returned with nothing to deliver, as `after_poll` and
/// `finalize` would (spec §7.3 items 1–2); `None`, changing nothing, where `after_poll` must instead.
pub(crate) fn end_first_poll(node: &NodeRef, shared: &Arc<RunControl>, own_stamp: Stamp) -> Option<Tokens> {
    let header: &Header = node.header();
    debug_assert!(
        shared.id() <= header.runs.load(Ordering::Relaxed),
        "lithia: a run's id is ahead of its node's count"
    );
    let mut work: AfterUnlock = AfterUnlock::default();
    let let_go: Option<Places>;
    {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        // A superseded, cancelled or torn-down run, or an item owed to epochs an earlier run released
        // (delivered through child epochs), goes through `after_poll`.
        let slot: RunSlot = match sched.body_run_state().run.take() {
            Some(slot)
                if slot.id == shared.id()
                    && !slot.restart
                    && !shared.is_cancelled()
                    && !(own_stamp.is_some() && slot.served.iter().any(|record: &Served| record.released)) =>
            {
                slot
            }
            other => {
                sched.body_run_state().run = other;
                return None;
            }
        };
        shared.set_first_done();
        // As `after_poll` at a first item, each record is released with the item's stamp (spec §7.3 item 2).
        let_go = end_unsuperseded(node, sched, slot.served, own_stamp, RunEnd::Finished, &mut work);
    }
    // The children are released before the tokens close, which the caller does (spec §11.4 step 6).
    Some(drain_end(header, work, let_go))
}

/// Ends, under its node's lock `sched`, a run with no successor: a success, or a failure for a shutdown, stabilized
/// with the releases of `served` raised to `own_stamp`; the places it let go of, to drop unlocked (spec §7.3, §7.4).
fn end_unsuperseded(
    node: &NodeRef,
    sched: &mut Sched,
    served: ServedList,
    own_stamp: Stamp,
    end: RunEnd,
    work: &mut AfterUnlock,
) -> Option<Places> {
    let header: &Header = node.header();
    match end {
        // `commit` cleared it already unless the run published nothing; only a run start, under this lock, sets it,
        // so it is tested first. The success clears the error before the release stabilizes it (spec §3.4).
        RunEnd::Finished => {
            if header.phase() & phase::PENDING != 0 {
                header.succeed(phase::PENDING);
            }
        }
        // No success: the node fails before the release stabilizes, so nothing sees it `Ready` first (spec §9.2,
        // §11.3).
        RunEnd::Shutdown => {
            if !header.is_ghost() {
                header.fail(Failure::new("runtime shut down", *header.site));
            }
        }
    }
    // Each record not yet released is released, or folded into an entry opened meanwhile; a poll that did not yield
    // has closed its tokens already.
    let mut released: usize = 0;
    let stabilized: Stamp = header.stabilize();
    work.stabilized(header, stabilized);
    for mut record in served {
        if !record.released {
            record.carry = record.carry.max(own_stamp).max(stabilized);
            released += usize::from(release_or_fold(&mut sched.body_run_state().entries, node, &record, work));
        }
        if record.tokens > 0 {
            work.closes.add(record.epoch, record.tokens);
        }
    }
    address_releases(sched, work, released);
    // Keyed nodes it did not reclaim are let go, and its creations' lineages are the ones the next run finds (§7.4).
    work.drain_holdover(sched);
    let let_go: Option<Places> = header
        .lineage()
        .or(sched.creations.as_deref().and_then(|creations: &CreatorState| creations.root_lineage.as_ref()))
        .map(|lineage: &Arc<Lineage>| lineage.rotate());
    if !work.released.is_empty() {
        sched.releasing = true;
    }
    let follow_up: bool = !whole_epochs_wait(header, sched)
        && sched.body_run_state().entries.values().any(|entry: &Entry| entry.is_ready());
    if end == RunEnd::Finished && follow_up && !sched.queued && !header.is_ghost() {
        sched.queued = true;
        work.spawns.push(node.clone());
    }
    wake_gated(sched, work);
    header.diag.under_way.store(true, Ordering::Release);
    let_go
}

/// Carries out a run end's `work` once its node's lock is released, after dropping the places `let_go`; returns the
/// tokens for the caller to close.
fn drain_end(header: &Header, work: AfterUnlock, let_go: Option<Places>) -> Tokens {
    drop(let_go);
    let releasing: bool = !work.released.is_empty();
    let closes: Tokens = drain_deferred(work);
    if releasing {
        header.lock_sched().releasing = false;
        crate::testing::progress::bump();
    }
    closes
}

/// A superseded run published its first item: the run that takes its epochs over releases them
/// with the item's stamp, so the children see the change even if the new run's item is equal.
pub(super) fn carry_published(node: &NodeRef, shared: &Arc<RunControl>, stamp: Stamp) {
    let mut guard: SchedGuard<'_> = node.header().lock_sched();
    if let Some(slot) = guard.body_run_state().run.as_mut().filter(|slot: &&mut RunSlot| slot.id == shared.id()) {
        for record in slot.served.iter_mut().filter(|record: &&mut Served| !record.released) {
            record.carry = record.carry.max(stamp);
        }
    }
}

/// A run that protected another produced its first item: input that waited for it supersedes it now.
pub(super) fn protect_ends(node: &NodeRef, shared: &Arc<RunControl>) {
    let header: &Header = node.header();
    let mut work: AfterUnlock = AfterUnlock::default();
    {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        let ran_at: Stamp = sched.body_run_state().ran_at;
        // As in `decide`: an entry runnable only for a reflow waits for the run to end.
        let waiting: bool =
            sched.body_run_state().entries.values().any(|entry: &Entry| entry.is_ready() && !entry.reflow_only(ran_at));
        if let Some(slot) =
            sched.body_run_state().run.as_mut().filter(|slot: &&mut RunSlot| slot.id == shared.id() && slot.protected)
        {
            slot.protected = false;
            // The run itself is polling, so it needs no wake.
            if waiting && !slot.restart {
                slot.supersede(header.site, &mut work);
            }
        }
    }
    drain(work);
}

/// Why a run stopped.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunEnd {
    /// The body returned or panicked, or the run was aborted at a poll boundary.
    Finished,
    /// The node's runtime shut down.
    Shutdown,
}

/// Ends a run: hands its epochs to the next run if superseded, otherwise closes them.
/// Returns tokens for the caller to close once it holds no strong reference to the node.
pub(crate) fn finalize(node: &NodeRef, shared: &Arc<RunControl>, end: RunEnd) -> Tokens {
    end_run(node, shared, end).unwrap_or_default()
}

/// `finalize`, or `None`, changing nothing, if the run is no longer its node's.
fn end_run(node: &NodeRef, shared: &Arc<RunControl>, end: RunEnd) -> Option<Tokens> {
    let header: &Header = node.header();
    let mut work: AfterUnlock = AfterUnlock::default();
    let mut let_go: Option<Places> = None;
    {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        let slot: RunSlot = match sched.body_run_state().run.take() {
            Some(slot) if slot.id == shared.id() => slot,
            other => {
                sched.body_run_state().run = other;
                return None;
            }
        };
        let restart: bool = slot.restart && end == RunEnd::Finished && !header.is_ghost();
        if restart || shared.is_cancelled() {
            work.take_generation(sched);
        }
        if restart {
            if !work.released.is_empty() {
                sched.releasing = true;
            }
            for record in slot.served {
                merge_served(&mut sched.body_run_state().handover, record);
            }
            if !sched.queued {
                sched.queued = true;
                work.spawns.push(node.clone());
            }
            wake_gated(sched, &mut work);
            header.diag.under_way.store(true, Ordering::Release);
        } else {
            let_go = end_unsuperseded(node, sched, slot.served, Stamp::NONE, end, &mut work);
        }
    }
    Some(drain_end(header, work, let_go))
}

/// Gives up on a node whose run task was dropped because its runtime shut down (spec §11.3).
pub(crate) fn abandon(node: &NodeRef, shared: &Arc<RunControl>) -> Tokens {
    let header: &Header = node.header();
    // The epochs the dropped run served: their children are told of the failure (spec §9.2).
    let served: ServedEpochs = {
        let guard: SchedGuard<'_> = header.lock_sched();
        match guard.run_slot() {
            Some(slot) if slot.id == shared.id() => {
                slot.served.iter().map(|s: &Served| (s.epoch.clone(), s.writers.clone())).collect()
            }
            _ => Vec::new(),
        }
    };
    // Ending the run fails the node, stabilized with its releases.
    let ended: Option<Tokens> = end_run(node, shared, RunEnd::Shutdown);
    let failed: bool = ended.is_some();
    let mut pending: Tokens = ended.unwrap_or_default();
    let mut work: AfterUnlock = AfterUnlock::default();
    {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        if sched.body_run_state().run.is_some() {
            return pending;
        }
        sched.queued = false;
        // Failed before what is left settles, so each release stabilizes the failure.
        if !failed && !header.is_ghost() {
            header.fail(Failure::new("runtime shut down", *header.site));
        }
        let ready: Vec<EpochId> = sched
            .body_run_state()
            .entries
            .iter()
            .filter(|(_, entry): &(&EpochId, &Entry)| entry.due.contains(RunReason::RUNNABLE))
            .map(|(id, _): (&EpochId, &Entry)| *id)
            .collect();
        for epoch in ready {
            settle(node, sched, epoch, &mut work);
        }
        let handover: ServedList = std::mem::take(&mut sched.body_run_state().handover);
        close_served(node, sched, handover, &mut work);
    }
    let ghost: bool = header.is_ghost();
    pending.append(drain_deferred(work));
    // Stabilized whether or not a child is left to reach, so its readers see the failure (spec §3.4); the epochs
    // released before it carry the stamp that stabilized it, which their children's readers of the state test.
    let stabilized: Stamp = if ghost {
        Stamp::NONE
    } else {
        if header.stabilize().is_some() {
            header.stamps.wake();
        }
        header.stamps.stabilized_stamp()
    };
    if !ghost && !served.is_empty() {
        // They were released before the node failed: the failure reaches them as an item that changed nothing.
        pending.append(deliver_children(node, &served, Batch::default(), stabilized, true));
    }
    pending
}

/// Stops the async block or generator feeding a source node after a write (spec §7.3 item 5).
pub(crate) fn kill_run(node: &NodeRef) {
    let shared: Option<Arc<RunControl>> = {
        let guard: SchedGuard<'_> = node.header().lock_sched();
        guard.run_slot().map(|slot: &RunSlot| slot.shared.clone())
    };
    if let Some(shared) = shared {
        shared.cancel();
        diag::Diag::Superseded { site: node.header().site, run: shared.id() }.emit();
        shared.wake();
    }
}

/// Settles every entry and run of a node that can no longer run; used by disposal.
pub(crate) fn retire(node: &NodeRef) {
    let header: &Header = node.header();
    let mut work: AfterUnlock = AfterUnlock::default();
    let shared: Option<Arc<RunControl>> = {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        // A plain source has no run state: it never runs, and nothing frames or seeds it.
        let epochs: Vec<EpochId> =
            sched.run_state().map_or_else(Vec::new, |runs: &RunSchedule| runs.entries.keys().copied().collect());
        for epoch in epochs {
            settle(node, sched, epoch, &mut work);
        }
        let handover: ServedList =
            sched.run_state_mut().map(|runs: &mut RunSchedule| std::mem::take(&mut runs.handover)).unwrap_or_default();
        close_served(node, sched, handover, &mut work);
        sched.queued = false;
        wake_gated(sched, &mut work);
        match sched.run_state_mut().and_then(|runs: &mut RunSchedule| runs.run.take()) {
            Some(slot) => {
                let shared: Arc<RunControl> = slot.shared.clone();
                close_served(node, sched, slot.served, &mut work);
                Some(shared)
            }
            None => None,
        }
    };
    if let Some(shared) = shared {
        shared.cancel();
        shared.wake();
    }
    drain(work);
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::{DerivedNode, SourceNode};
    use crate::api::options::{Options, Policies};
    use crate::api::site::{Site, SiteCounter};
    use crate::engine::sync::AtomicUsize;
    use crate::expand::capture::Captured;
    use crate::expand::create::{derived, node_ref, source};
    use crate::expand::options::DefaultComparator;
    use crate::{ErrorReader, State, StateReader};
    use futures_core::Stream;
    use std::pin::Pin;
    use std::task::{Context, Poll, Wake, Waker};

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SiteCounter = SiteCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "node", "", "", &HELD);

    /// A waker that counts its wakes, and those that came while `node`'s scheduling lock was held: on a runtime of
    /// one thread, by the thread waking it.
    struct LockProbe {
        node: NodeRef,
        wakes: AtomicUsize,
        locked: AtomicUsize,
    }

    impl Wake for LockProbe {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::SeqCst);
            if self.node.header().parts.sched().is_locked() {
                self.locked.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    impl LockProbe {
        fn new(node: NodeRef) -> Arc<LockProbe> {
            Arc::new(LockProbe { node, wakes: AtomicUsize::new(0), locked: AtomicUsize::new(0) })
        }

        /// Polls `stream` with this probe as its waker until it waits, so the next change wakes the probe.
        fn arm<S: Stream + Unpin>(self: &Arc<Self>, stream: &mut S) {
            let waker: Waker = Waker::from(self.clone());
            let mut cx: Context<'_> = Context::from_waker(&waker);
            while let Poll::Ready(Some(_)) = Pin::new(&mut *stream).poll_next(&mut cx) {}
        }
    }

    #[test]
    fn a_run_its_runtime_drops_is_stabilized_failed_and_never_ready_first() {
        let doomed: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let (input, node): (SourceNode<u32>, DerivedNode<u32>) = doomed.block_on(async {
            let input: SourceNode<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            // Suspended for good once its first poll has released its epochs.
            let node: DerivedNode<u32> = crate::expand::create::derived_async(
                &SITE,
                &[node_ref(&input)],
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
        assert_eq!(erased.header().state(), State::Pending);
        // Each stabilization that changes the state or the error wakes the streams' channel once.
        let stabilizes: tokio::sync::watch::Receiver<crate::engine::graph::node::ChangeSeq> = {
            let mut slot: MutexGuard<'_, Option<crate::engine::graph::node::ChangeSender>> =
                erased.header().stamps.watchers.lock();
            slot.get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe()
        };
        drop(doomed);
        assert_eq!(erased.header().state(), State::Failed);
        let error: Option<Arc<Failure>> = erased.header().stabilized_error();
        assert_eq!(error.map(|failure: Arc<Failure>| failure.message.clone()).as_deref(), Some("runtime shut down"));
        assert_eq!(*stabilizes.borrow(), 1, "the shutdown stabilized a state between `Pending` and `Failed`");
        drop((input, node));
    }

    #[test]
    fn what_a_node_stabilizes_follows_its_phase_alone() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceNode<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let node: DerivedNode<u32> = derived(
                &SITE,
                &[node_ref(&input)],
                &Captured::default(),
                0,
                || 0,
                Options::new(Policies::new()),
                |_: DefaultComparator<u32>| None,
            );
            // Not run yet, on a runtime of one thread this task holds: `Pending` from its creation, which its first
            // run's passage leaves stabilized.
            let erased: NodeRef = node.node.erased();
            let header: &Header = erased.header();
            assert_eq!(header.state(), State::Pending);
            header.begin_run();
            assert_eq!(header.stabilize(), Stamp::NONE);
            header.succeed(phase::PENDING);
            assert!(header.stabilize().is_some() && header.state() == State::Ready);
            // A later run's `Pending` is stabilized only once a poll lets it be, and no longer once an item clears it.
            header.begin_run();
            assert_eq!(header.stabilize(), Stamp::NONE, "a synchronous run's passing `Pending` is never stabilized");
            header.show_pending();
            assert!(header.stabilize().is_some() && header.state() == State::Pending);
            header.succeed(phase::PENDING);
            assert!(header.stabilize().is_some() && header.state() == State::Ready);
            // A node no longer pending stabilizes no `Pending`.
            header.show_pending();
            assert_eq!(header.stabilize(), Stamp::NONE);
        });
    }

    #[test]
    fn a_stabilization_wakes_state_and_error_streams_with_no_scheduling_lock_held() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceNode<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let read: SourceNode<u32> = input.clone();
            // Fails on an odd input: its next run, which succeeds, ends in one section that stabilizes under its lock.
            let failing: DerivedNode<u32> = derived(
                &SITE,
                &[node_ref(&input)],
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
            let strict: DerivedNode<u32> = derived(
                &SITE,
                &[node_ref(&failing)],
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
            }
        });
    }
}
