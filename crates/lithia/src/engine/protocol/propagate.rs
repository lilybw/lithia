// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Framing, releases and deciding an entry: run, settle, join a run, or cut (spec §7.1–§7.4).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::options::resilience::{Fails, Resilience};
use crate::engine::diag::DiagnosticAfterUnlock;
use crate::engine::graph::ids::{NodeId, PropagationWindowId, RunId, Stamp};
use crate::engine::graph::node::{AnyNode, NodeRef, Parents, Readers};
use crate::engine::graph::parts::Edge;
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::entries::{OpenEntry, RunReason};
use crate::engine::graph::scheduling::run_slot::{RunSlot, ServedPropagationWindow, WaitingInput, merge_served};
use crate::engine::graph::scheduling::{RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::{SubNodesChanged, change_for};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::constant::changes_no_more;
use crate::engine::lifetime::last_item;
use crate::engine::protocol::after_unlock::{AfterUnlock, Release, drain, moved_on};
use crate::engine::sync::MutexGuard;
use crate::{Failure, Site, State};

/// Failures of a node's parents that fail it in turn.
pub(super) type Causes = Vec<Arc<Failure>>;

/// A writer the writer check refused in `window`: it reruns once the propagation window has settled, leaving
/// alone what it wrote on the chain (spec §7.4).
pub(super) struct CutRerun {
    pub(super) node: crate::engine::graph::node::WeakNodeRef,
    pub(super) window: std::sync::Weak<PropagationWindow>,
    pub(super) writers: WriterSet,
    /// The node's run id as it was cut, which names the block refused of an async source.
    pub(super) run_at_cut: RunId,
    /// The refused entry's reasons that a parent's failure does not cancel, which the rerun carries on.
    pub(super) reasons_outlasting_a_failure: RunReason,
}

/// Opens an entry on every node downstream of `root` in `window`, through `readers`, the edges to its sub-nodes its
/// obligation captured, so each wait counted here is one its parent's release will meet.
pub(crate) fn frame(
    root: &dyn AnyNode,
    readers: &[(NodeRef, SubNode)],
    window: &Arc<PropagationWindow>,
    work: &mut AfterUnlock,
) {
    let mut stack: Vec<(NodeRef, Readers)> = Vec::new();
    for (child, sub_node) in readers {
        let framed: Option<Readers> = frame_child(root, *sub_node, child, &mut child.scheduling().lock(), window);
        stack.extend(framed.map(|grandchildren: Readers| (child.clone(), grandchildren)));
    }
    frame_below(stack, window, work);
}

/// Frames the children of each node of `stack`, whose entry in `window` framing or a seed opened, and what is below them.
fn frame_below(mut stack: Vec<(NodeRef, Readers)>, window: &Arc<PropagationWindow>, work: &mut AfterUnlock) {
    // Below the first level each node is held once per edge, taken from its parent's subscriber list: on
    // the stack while its children are framed, then in `drop_after_unlock` until the step's drain, after every
    // lock is released (spec §11.4, step 4).
    while let Some((parent, readers)) = stack.pop() {
        for (child, sub_node) in readers {
            let framed: Option<Readers> = {
                let mut sched: SchedulingLockGuard<'_> = child.scheduling().lock();
                // This edge would wait for the release of the parent's own entry, which its end settles for every edge:
                // once it has ended, that may have gone by.
                if parent.runs_no_more() {
                    None
                } else {
                    frame_child(parent.as_node(), sub_node, &child, &mut sched, window)
                }
            };
            match framed {
                Some(grandchildren) => stack.push((child, grandchildren)),
                None => work.drop_after_unlock.push(child),
            }
        }
        work.drop_after_unlock.push(parent);
    }
}

/// Frames the edge of `child`, locked as `sched`, to `parent`'s sub-node `sub_node` in `window` unless either is a ghost; the
/// edges to the child's sub-nodes, to frame next, if this opened its entry and no run of its own still owes the propagation window.
#[inline(always)]
pub(super) fn frame_child(
    parent: &dyn AnyNode,
    sub_node: SubNode,
    child: &NodeRef,
    sched: &mut SchedulingState,
    window: &Arc<PropagationWindow>,
) -> Option<Readers> {
    match child.edge_index(parent.identity().id, sub_node) {
        None => None,
        // The disposal of an output is no change to run on, whatever its host-node releases later (spec §10.4).
        Some(_) if child.runs_no_more() || parent.sub_node_is_disposed(sub_node) => None,
        Some(index) => {
            let (entry, framed): (&mut OpenEntry, Option<Readers>) = sched.open_entry(window);
            entry.owed_releases.add(index);
            entry.due.remove(RunReason::RUNNABLE);
            framed
        }
    }
}

/// Reruns a cut writer in a child of the settled propagation window, as a forced rerun on the chain without
/// itself, leaving alone what it wrote there; one cut again reruns once more, with more left alone.
pub(super) fn rerun_cut(rerun: CutRerun) {
    let Some(node) = rerun.node.upgrade() else {
        return;
    };
    let mut work: AfterUnlock = AfterUnlock::default();
    seed_cut_rerun(&node, rerun, &mut work);
    crate::testing::cut_reruns::note_seeded(&node);
    work.drop_after_unlock.push(node);
    drain(&mut work);
}

/// Seeds the cut rerun of `node`, unless there is none to come: the node was disposed, or the block refused is no
/// longer its block.
fn seed_cut_rerun(node: &NodeRef, rerun: CutRerun, work: &mut AfterUnlock) {
    let Some(parent) = rerun.window.upgrade() else {
        return;
    };
    if node.runs_no_more() {
        return;
    }
    if !node.is_async_source() {
        node.scheduling().lock().creations_mut().cut_rerun_windows.push(parent.clone());
    } else if !node.refused_block_leaves_alone(rerun.run_at_cut, &parent) {
        // A block runs once: one that started from another propagation window, or that a write or a keyed refresh
        // replaced, has no rerun, and the block in its place is not the one refused (spec §8).
        return;
    }
    let writers: WriterSet = rerun.writers.without(Some(node.identity().writer));
    let kind: Seed = Seed::CutRerun(rerun.reasons_outlasting_a_failure);
    rerun_in_child_window(node, &mut node.scheduling().lock(), &parent, &writers, kind, work);
}

/// A rerun opened in a child window, whose guard token the step closes, with the children of its node still to frame.
pub(super) struct ChildWindowRerun {
    node: NodeRef,
    window: Arc<PropagationWindow>,
    to_frame: Option<Readers>,
}

/// Seeds `node`, locked as `sched`, in a new child window of `parent`, a propagation window it settled before it ran on
/// what reached it there, on the chain `writers`; the step's drain frames its children and decides it (spec §7.2, §7.4).
pub(super) fn rerun_in_child_window(
    node: &NodeRef,
    sched: &mut SchedulingState,
    parent: &Arc<PropagationWindow>,
    writers: &WriterSet,
    kind: Seed,
    work: &mut AfterUnlock,
) {
    if node.runs_no_more() {
        return;
    }
    let window: Arc<PropagationWindow> = PropagationWindow::child(parent);
    let to_frame: Option<Readers> = open_seeded_entry(node, sched, &window, writers, kind);
    work.closes.push(window.clone());
    work.child_window_reruns.push(ChildWindowRerun { node: node.clone(), window, to_frame });
}

/// Frames the children of a rerun's node in its child window, then decides the node there.
pub(super) fn start_child_window_rerun(rerun: ChildWindowRerun, work: &mut AfterUnlock) {
    let ChildWindowRerun { node, window, to_frame }: ChildWindowRerun = rerun;
    let held: bool = frame_held(&node, to_frame, &window, work);
    let holds: [(NodeId, PropagationWindowId); 1] = [(node.identity().id, window.id)];
    evaluate_ready_entries(&node, if held { &holds } else { &[] }, work);
    work.drop_after_unlock(node);
}

/// The change a release carries, and whether its children were counted for it (spec §7.2).
#[derive(Clone, Copy)]
pub(super) struct Carry<'a> {
    /// Change stamp to compare against each child's last run, or 0.
    pub(super) stamp: Stamp,
    /// The release brings the changes after it, up to `stamp` (spec §7.6).
    pub(super) since: Stamp,
    /// `None` if each child waits on it; else its propagation window, in which an uncounted release opens entries
    /// only for a change, so it holds the propagation window where a counted one names it by id.
    pub(super) uncounted: Option<&'a Arc<PropagationWindow>>,
}

/// Releases each edge of `readers` that waits on `from` in `window`, once, a child with several edges on each; an
/// uncounted release reaches a child it carries a change to, or that owes a window through a run (spec §7.2, §7.6).
pub(super) fn release_children(
    from: &dyn AnyNode,
    readers: Readers,
    window: PropagationWindowId,
    carry: Carry<'_>,
    writers: &WriterSet,
    origin: Option<&'static Site>,
    work: &mut AfterUnlock,
) {
    for (child, sub_node) in readers {
        let queued: bool = {
            let mut guard: SchedulingLockGuard<'_> = child.scheduling().lock();
            let sched: &mut SchedulingState = &mut guard;
            let index: Option<usize> = child.edge_index(from.identity().id, sub_node);
            // An edge takes the change of the sub-node it reads (spec §7.6).
            let ran_at: Stamp = sched.body_run_state().ran_at;
            let stamp: Stamp = change_for(from.sub_node_stamp(sub_node), carry.since, carry.stamp, ran_at);
            let entry: Option<&mut OpenEntry> = match (index, carry.uncounted) {
                (None, _) => None,
                (Some(index), None) => sched.body_run_state().entries.get_mut(&window).and_then(
                    |entry: &mut OpenEntry| -> Option<&mut OpenEntry> {
                        entry.owed_releases.take(index).then_some(entry)
                    },
                ),
                // Uncounted: an entry framing opened takes the change but keeps its counted waits.
                (Some(_), Some(_)) if sched.body_run_state().entries.contains_key(&window) => {
                    sched.body_run_state().entries.get_mut(&window)
                }
                // Opens an entry for a change the child has not seen, and for one its last run absorbed:
                // `decide` joins that to a run still owing a propagation window or, once the run has released,
                // settles it with the child's newer version, so the child's own children test it (spec §7.2,
                // Settling unchanged). It also opens one for a parent's failure or recovery, which a child under
                // `resilience: PARTIAL` or `NONE` sees (spec §9.2). A ghost or a constant runs no more, and what a
                // disposed parent changed last its disposal delivers.
                (Some(_), Some(opens))
                    if !child.runs_no_more()
                        && !from.sub_node_is_disposed(sub_node)
                        && (stamp > sched.body_run_state().ran_at
                            || (stamp.is_some()
                                && (sched.body_run_state().owes_a_release()
                                    || child.visible_state().version.load(Ordering::SeqCst) > stamp))
                            || !matches!(child.identity().shape.resilience.0, Fails::Never)) =>
                {
                    Some(sched.body_run_state().open_unframed(opens))
                }
                (Some(_), Some(_)) => None,
            };
            if let Some(entry) = entry {
                entry.writers.union(writers);
                entry.newest = entry.newest.max(stamp);
                if origin.is_some() {
                    entry.origin = origin;
                }
                if entry.writers.contains(child.identity().writer) {
                    entry.due.insert(RunReason::CUT);
                }
                entry.is_undecided() && decide(&child, sched, window, work)
            } else {
                false
            }
        };
        // Taken from a subscriber list and dropped with no lock held: a queued child goes to the
        // step's spawns as it is, any other to `drop_after_unlock`, which holds a last reference (spec §11.4, step 4).
        if queued {
            work.spawns.push(child);
        } else {
            work.drop_after_unlock(child);
        }
    }
}

/// The message of the failure a ghost parent under `disposed: FAIL` contributes to its children's (spec §9.2).
const DISPOSED: &str = "parent disposed";

/// Failures of the parents that fail the node, if its resilience gives way to them: each parent's stabilized state and
/// error, which its readers see (spec §3.4, §9.2).
#[inline(always)]
pub(super) fn parent_failures(node: &NodeRef, resilience: Resilience) -> Option<Causes> {
    let all: bool = match resilience.0 {
        Fails::Never => return None,
        Fails::WhenAny => false,
        Fails::WhenAll => true,
    };
    let parents: MutexGuard<'_, Option<Parents>> = node.lock_parents()?;
    let read: PartsRead<'_> = parts_read(node, parents.as_ref()?);
    let mut causes: Causes = Vec::new();
    for (parent, output) in read.iter().copied() {
        let visible: &VisibleState = parent.visible_state_of(output);
        match visible.state() {
            // Stabilized only under `disposed: FAIL`. The failure it contributes already is kept, so a failure that
            // holds again is the same one.
            State::Ghost => causes.push(disposed(node.as_node(), parent.site_of(output))),
            State::Failed => causes.push(
                visible.stabilized_error().unwrap_or_else(|| Arc::new(Failure::new("failed", *parent.site_of(output)))),
            ),
            _ => {}
        }
    }
    let holds: bool = !causes.is_empty() && (!all || causes.len() == read.len());
    holds.then_some(causes)
}

/// Whether the parents that fail `node` for good, which can't change any more, would not fail it by themselves: the
/// others may still recover, and `node` with them (spec §9.2, §10.5).
pub(crate) fn may_recover(node: &NodeRef) -> bool {
    let parents: MutexGuard<'_, Option<Parents>> = match node.lock_parents() {
        Some(parents) => parents,
        None => return false,
    };
    let Some(list) = parents.as_ref() else {
        return false;
    };
    let fails_for_good = |(parent, output): &(&NodeRef, Option<u32>)| {
        matches!(parent.visible_state_of(*output).state(), State::Ghost | State::Failed)
            && changes_no_more(parent, *output)
    };
    let read: PartsRead<'_> = parts_read(node, list);
    match node.identity().shape.resilience.0 {
        Fails::Never => true,
        Fails::WhenAny => !read.iter().any(fails_for_good),
        Fails::WhenAll => !read.iter().all(fails_for_good),
    }
}

/// The nodes a child reads, by their host-node where one is an output.
type PartsRead<'a> = smallvec::SmallVec<[(&'a NodeRef, Option<u32>); 4]>;

/// Each node that `node`, of the parents `list`, reads, once: an output is a parent as any other (spec §3.7 rule 7).
fn parts_read<'a>(node: &NodeRef, list: &'a Parents) -> PartsRead<'a> {
    let mut read: smallvec::SmallVec<[(NodeId, Option<u32>); 4]> =
        node.edges().iter().map(|edge: &Edge| (edge.parent, edge.sub_node.output())).collect();
    read.sort_unstable();
    read.dedup();
    let of = |id: NodeId| list.iter().find(|parent: &&NodeRef| parent.identity().id == id);
    read.into_iter().filter_map(|(id, output): (NodeId, Option<u32>)| Some((of(id)?, output))).collect()
}

/// The failure a ghost parent created at `site` contributes to `node`: the one its error names already, if
/// any, else a new one (spec §9.2).
fn disposed(node: &dyn AnyNode, site: &'static Site) -> Arc<Failure> {
    let kept: Option<Arc<Failure>> = node.visible_state().error().and_then(|error: Arc<Failure>| {
        error
            .causes
            .iter()
            .find(|cause: &&Arc<Failure>| cause.causes.is_empty() && cause.message == DISPOSED && cause.site == *site)
            .cloned()
    });
    kept.unwrap_or_else(|| Arc::new(Failure::new(DISPOSED, *site)))
}

/// Whether a sub-node the node reads of a parent, its value, its state or its error, changed after `ran_at`, the start
/// of the node's last run (spec §7.6).
pub(super) fn parents_changed_since(node: &NodeRef, ran_at: Stamp) -> bool {
    let Some(parents) = node.lock_parents() else {
        return false;
    };
    parents.as_ref().is_some_and(|list: &Parents| {
        list.iter().any(|parent: &NodeRef| last_item::newest_change_from(node.as_node(), parent) > ran_at)
    })
}

/// Propagation windows a `batches: WHOLE` node lets become ready while it waits before it runs on them anyway.
pub(crate) const WHOLE_PROPAGATION_WINDOWS_BOUND: u32 = 64;

/// Whether a `batches: WHOLE` node still waits for a propagation window that has reached it to become ready.
#[inline(always)]
pub(super) fn whole_propagation_windows_wait(node: &dyn AnyNode, sched: &SchedulingState) -> bool {
    node.identity().shape.whole_batches()
        && sched.run_state().is_some_and(|runs: &RunSchedule| {
            runs.whole_deferred < WHOLE_PROPAGATION_WINDOWS_BOUND
                && runs.entries.values().any(|entry: &OpenEntry| !entry.owed_releases.is_empty())
        })
}

/// Fails a node whose resilience gave way to its parents' failures (spec §9.2). A failure that holds again with the
/// same causes is the same failure: the node keeps it, so its error's readers do not rerun and it is logged once.
pub(super) fn fail_by_parents(node: &dyn AnyNode, sched: &mut SchedulingState, causes: Causes, work: &mut AfterUnlock) {
    // Its ready entries settle without a run, a cut rerun's among them: what that rerun was to leave alone is no later
    // run's (spec §7.4).
    if let Some(creations) = sched.creations.as_deref_mut() {
        work.cut_rerun_windows.append(&mut creations.cut_rerun_windows);
    }
    let same = |error: &Arc<Failure>| -> bool {
        error.causes.len() == causes.len()
            && error.causes.iter().zip(&causes).all(|(was, is): (&Arc<Failure>, &Arc<Failure>)| Arc::ptr_eq(was, is))
    };
    if node.visible_state().inherited_failure().as_ref().is_some_and(same) {
        return;
    }
    let parent: String = causes.first().map(|cause: &Arc<Failure>| cause.message.clone()).unwrap_or_default();
    work.diags.push(DiagnosticAfterUnlock::ParentsFailed { site: node.identity().site, parent });
    node.parents_failed(Arc::new(Failure { causes, ..Failure::new("parent failed", *node.identity().site) }));
}

/// Whether what the last run of `node`, locked as `sched`, gave stands once its parents fail it no more, as far as the
/// stamps don't tell: it ran, and neither it nor what it handed over failed, or it goes on (spec §9.2).
pub(crate) fn last_run_stands(node: &dyn AnyNode, runs: &RunSchedule) -> bool {
    runs.ran_at.is_some() && (runs.run_in_flight.is_some() || !node.failed_by_itself())
}

/// Decides what a ready entry does: run, wait for the run in flight, or settle (spec §7.2). True if
/// it queued a run of `node`, which the caller then hands to `work.spawns`.
#[must_use]
#[inline(always)]
pub(super) fn decide(
    node: &NodeRef,
    sched: &mut SchedulingState,
    window: PropagationWindowId,
    work: &mut AfterUnlock,
) -> bool {
    if node.visible_state().is_ghost() {
        settle(node, sched, window, work);
        return false;
    }
    if sched.creation_undelivered {
        return false;
    }
    let Some(entry) = sched.body_run_state().entries.get(&window) else {
        return false;
    };
    if entry.due.contains(RunReason::CUT) {
        work.diags.push(DiagnosticAfterUnlock::Cut {
            writer: node.identity().site,
            is_effect: node.is_effect(),
            written: entry.origin,
        });
        work.cut_reruns.push(CutRerun {
            node: Arc::downgrade(node),
            window: Arc::downgrade(&entry.window),
            writers: entry.writers.clone(),
            run_at_cut: node.scheduling().current_run.load(Ordering::SeqCst),
            reasons_outlasting_a_failure: entry.reasons_outlasting_a_failure(),
        });
        sched.cut_reruns_owed.note_cut();
        settle(node, sched, window, work);
        return false;
    }
    let outlasting: bool = !entry.reasons_outlasting_a_failure().is_empty();
    let mut force: bool = false;
    match parent_failures(node, node.identity().shape.resilience) {
        Some(causes) => {
            // A run in flight goes on: what it read had not failed.
            fail_by_parents(node.as_node(), sched, causes, work);
            let runs: &mut RunSchedule = sched.body_run_state();
            let for_a_reflow: bool =
                runs.entries.get(&window).is_some_and(|entry: &OpenEntry| entry.reflow_only(runs.ran_at));
            // A reflow waits for that run, failed or not.
            if !for_a_reflow || runs.run_in_flight.is_none() {
                // A reason the failure does not cancel leaves the node no last run, so recovery reruns it (spec §9.2).
                if outlasting {
                    runs.ran_at = Stamp::NONE;
                }
                // The run may still be in its first poll, which releases this window with its own (spec §7.2).
                if !join_run(node, sched, window, work) {
                    settle(node, sched, window, work);
                }
                return false;
            }
        }
        // Recovered: a change of state, which reruns the node only if its last run doesn't stand or a parent changed, as
        // it reads that parent, since that run; otherwise it shows what it does by itself (spec §9.2).
        None if node.visible_state().inherits_a_failure() => {
            let runs: &RunSchedule = sched.body_run_state();
            force = !last_run_stands(node.as_node(), runs) || parents_changed_since(node, runs.ran_at);
            // A run that is to start ends the failure as it begins; one that goes on shows what the node is meanwhile.
            if !force || runs.run_in_flight.is_some() {
                node.parents_recovered();
            }
        }
        None => {}
    }
    let ran_at: Stamp = sched.body_run_state().ran_at;
    let Some(entry) = sched.body_run_state().entries.get_mut(&window) else {
        return false;
    };
    entry.due.set(RunReason::FORCE, force || entry.due.contains(RunReason::FORCE));
    // An async source is due for a block that has yet to start, which runs once: the run that took it absorbed the
    // seed that brings it, as a refresh's delivered after the block started (spec §8; §10.1, Keyed nodes).
    let due: bool = if node.is_async_source() {
        node.has_unstarted_block()
    } else {
        entry.runs_whatever_the_stamps_say() || entry.newest > ran_at
    };
    if !due {
        if entry.newest.is_some() || node.is_async_source() {
            // A run started after this change absorbed it: the propagation window waits for its item, or its
            // successor's.
            if join_run(node, sched, window, work) {
                return false;
            }
            // That run has released, or ended: the children test the node's current version.
            if let Some(entry) = sched.body_run_state().entries.get_mut(&window) {
                entry.carry = entry.carry.max(node.visible_state().version.load(Ordering::SeqCst));
            }
        }
        settle(node, sched, window, work);
        return false;
    }
    entry.due.insert(RunReason::RUNNABLE);
    let reflow_only: bool = entry.reflow_only(ran_at);
    let mut whole_wait: bool = whole_propagation_windows_wait(node.as_node(), sched);
    if whole_wait && sched.body_run_state().run_in_flight.is_none() {
        // Input that never pauses would keep it waiting: past the bound it runs on what is ready.
        sched.body_run_state().whole_deferred += 1;
        if sched.body_run_state().whole_deferred >= WHOLE_PROPAGATION_WINDOWS_BOUND {
            work.diags.push(DiagnosticAfterUnlock::WholePropagationWindowsBound { site: node.identity().site });
            whole_wait = false;
        }
    }
    match sched.body_run_state().run_in_flight.as_mut() {
        // Under `batches: WHOLE`, the last propagation window to become ready starts the run (or `settle` does).
        None if whole_wait => false,
        None => {
            work.take_generation(sched);
            let queue: bool = !sched.queued;
            sched.queued = true;
            queue
        }
        // What waits for a run that has released waits for what its body awaits, so it holds no propagation window open
        // meanwhile, and `flush` returns (spec §7.2, §11.3).
        Some(slot) if slot.keeps_waiting(reflow_only) && slot.has_released() => {
            settle_waiting_input(node, sched, window, work);
            false
        }
        Some(slot) => {
            // A run that took over another's propagation windows is protected until a poll of it that emitted has
            // released: the entry waits, coalescing with any later ones, and supersedes it then, or runs after it ends.
            if !slot.keeps_waiting(reflow_only) && !slot.restart {
                slot.supersede(node.identity().site, work);
                work.wakes.push(slot.control.clone());
            }
            false
        }
    }
}

/// The last propagation window a `batches: WHOLE` node waited for has left: the run a handover or the other
/// entries made due starts.
fn queue_whole(node: &NodeRef, sched: &mut SchedulingState, work: &mut AfterUnlock) {
    if node.identity().shape.whole_batches()
        && sched.body_run_state().run_in_flight.is_none()
        && !sched.queued
        && !whole_propagation_windows_wait(node.as_node(), sched)
        && (!sched.body_run_state().handover.is_empty()
            || sched.body_run_state().entries.values().any(|entry: &OpenEntry| entry.due.contains(RunReason::RUNNABLE)))
    {
        work.take_generation(sched);
        sched.queued = true;
        work.spawns.push(node.clone());
    }
}

/// Hands an entry over to what releases it with its own item or end, and returns whether any does: the run in flight or
/// the handover of a superseded one, or once that has released, the first polls due of its loads (spec §7.2).
pub(super) fn join_run(
    node: &NodeRef,
    sched: &mut SchedulingState,
    window: PropagationWindowId,
    work: &mut AfterUnlock,
) -> bool {
    if !sched.body_run_state().owes_a_release() {
        return false;
    }
    let Some(entry) = sched.body_run_state().entries.remove(&window) else {
        return false;
    };
    if sched.body_run_state().entries.is_empty() {
        sched.body_run_state().whole_deferred = 0;
    }
    moved_on(node, sched, work);
    let carry: Stamp = entry_carry(node.as_node(), &entry);
    let OpenEntry { window, writers, children_counted, .. } = entry;
    let record: ServedPropagationWindow =
        ServedPropagationWindow { window, writers, tokens: 1, released: false, carry, children_counted };
    if let Some(owing) = sched.body_run_state().owing_a_release(record.window.id) {
        merge_served(owing, record);
    }
    queue_whole(node, sched, work);
    true
}

/// What a run taking `entry` releases with: its carry, raised to the node's version if a run published
/// that version after the entry's change, which it may have read (spec §7.2, Settling unchanged).
#[inline(always)]
pub(super) fn entry_carry(node: &dyn AnyNode, entry: &OpenEntry) -> Stamp {
    let version: Stamp = node.visible_state().version.load(Ordering::SeqCst);
    if entry.newest.is_some() && version > entry.newest { entry.carry.max(version) } else { entry.carry }
}

/// What a release brings the changes after (spec §7.6): those after `own`, before the first change its step adds,
/// unless it hands on `carried`, whose changes of several sub-nodes only the newest names, so any may be among them.
pub(super) fn brought_since(carried: Stamp, own: Stamp) -> Stamp {
    if carried.is_some() { Stamp::NONE } else { own }
}

/// Closes an entry without running; its children are released unless a run still owes them.
pub(super) fn settle(node: &NodeRef, sched: &mut SchedulingState, window: PropagationWindowId, work: &mut AfterUnlock) {
    let Some(entry) = sched.body_run_state().entries.remove(&window) else {
        return;
    };
    if sched.body_run_state().entries.is_empty() {
        sched.body_run_state().whole_deferred = 0;
    }
    moved_on(node, sched, work);
    queue_whole(node, sched, work);
    match sched.body_run_state().owed_mut(window) {
        Some(served) => {
            served.carry = served.carry.max(entry.carry);
            served.writers.union(&entry.writers);
            served.children_counted |= entry.children_counted;
        }
        None => {
            // A node stabilizes a changed state or error with the release (spec §7.6, State and error stamps).
            let before: Stamp = crate::engine::graph::ids::now();
            let stabilized: Stamp = node.stabilize();
            work.stabilized(node.as_node(), stabilized);
            work.release(Release {
                // The walk's reference may be the last; the release holds the node until it is carried out.
                from: node.clone(),
                readers: sched.readers(&SubNodesChanged::Every),
                window: entry.window.id,
                since: brought_since(entry.carry, before),
                carry: entry.carry.max(stabilized),
                writers: entry.writers,
                origin: entry.origin,
                uncounted: (!entry.children_counted).then(|| entry.window.clone()),
            });
        }
    }
    work.closes.push(entry.window);
}

/// Settles the entry of `window`, whose input waits for a run that has released, and leaves the input with that run. Its
/// children test the node's version if a run published it after the change, which it may have read (spec §7.2).
fn settle_waiting_input(
    node: &NodeRef,
    sched: &mut SchedulingState,
    window: PropagationWindowId,
    work: &mut AfterUnlock,
) {
    let RunSchedule { run_in_flight, entries, .. } = sched.body_run_state();
    if let (Some(slot), Some(entry)) = (run_in_flight.as_mut(), entries.get_mut(&window)) {
        entry.carry = entry_carry(node.as_node(), entry);
        slot.keep_waiting_input(WaitingInput {
            window: entry.window.clone(),
            writers: entry.writers.clone(),
            newest: entry.newest,
            due: entry.reasons_to_rerun(),
        });
    }
    settle(node, sched, window, work);
}

/// Settles the entries that came due before the run in flight had released, and still wait for it now that it has.
pub(super) fn settle_input_that_waited(node: &NodeRef, sched: &mut SchedulingState, work: &mut AfterUnlock) {
    let RunSchedule { run_in_flight, entries, ran_at, .. } = sched.body_run_state();
    let Some(slot) = run_in_flight.as_ref().filter(|slot: &&RunSlot| slot.has_released()) else {
        return;
    };
    let waiting: Vec<PropagationWindowId> = entries
        .iter()
        .filter(|(_, entry): &(&PropagationWindowId, &OpenEntry)| {
            entry.is_ready() && slot.keeps_waiting(entry.reflow_only(*ran_at))
        })
        .map(|(id, _): (&PropagationWindowId, &OpenEntry)| *id)
        .collect();
    for window in waiting {
        settle_waiting_input(node, sched, window, work);
    }
}

/// Decides every ready entry not yet marked runnable, once it lifts the holds in `held` its caller's
/// seeds took on this node's entries, their children framed (spec §7.2, Framing).
pub(super) fn evaluate_ready_entries(node: &NodeRef, held: &[(NodeId, PropagationWindowId)], work: &mut AfterUnlock) {
    let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
    let sched: &mut SchedulingState = &mut guard;
    for (_, window) in held.iter().filter(|(id, _): &&(NodeId, PropagationWindowId)| *id == node.identity().id) {
        if let Some(entry) = sched.body_run_state().entries.get_mut(window) {
            entry.due.remove(RunReason::FRAMING);
        }
    }
    let ready: Vec<PropagationWindowId> = sched
        .body_run_state()
        .entries
        .iter()
        .filter(|(_, entry): &(&PropagationWindowId, &OpenEntry)| entry.is_undecided())
        .map(|(id, _): (&PropagationWindowId, &OpenEntry)| *id)
        .collect();
    for window in ready {
        if sched.body_run_state().entries.contains_key(&window) && decide(node, sched, window, work) {
            work.spawns.push(node.clone());
        }
    }
}

/// How a node is seeded into a propagation window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Seed {
    /// A new node's first run.
    First,
    /// A refreshed node reruns.
    Rerun,
    /// A cut writer reruns, with its refused entry's reasons that a parent's failure does not cancel.
    CutRerun(RunReason),
    /// Input that waited for a run: its change, and what its entries were due for besides (spec §7.2, During a run).
    WaitingInput(Stamp, RunReason),
    /// A `lithia::reflow`, which took this stamp.
    Reflow(Stamp),
}

/// Seeds `node` in `window` and frames its children; true if it holds the entry until its caller
/// evaluates the node, which no other step may decide before the children are framed (spec §7.2, Framing).
pub(super) fn seed(
    node: &NodeRef,
    window: &Arc<PropagationWindow>,
    writers: &WriterSet,
    kind: Seed,
    work: &mut AfterUnlock,
) -> bool {
    let created: Option<Readers> = {
        let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        if kind == Seed::First {
            guard.creation_undelivered = false;
        }
        if node.runs_no_more() {
            return false;
        }
        open_seeded_entry(node, &mut guard, window, writers, kind)
    };
    frame_held(node, created, window, work)
}

/// Opens the entry a seed of `node`, locked as `sched`, brings in `window`; the edges to its children if the entry is
/// held until they are framed.
fn open_seeded_entry(
    node: &NodeRef,
    sched: &mut SchedulingState,
    window: &Arc<PropagationWindow>,
    writers: &WriterSet,
    kind: Seed,
) -> Option<Readers> {
    let (entry, framed): (&mut OpenEntry, Option<Readers>) = sched.open_entry(window);
    match kind {
        Seed::First => entry.due.insert(RunReason::FIRST),
        Seed::Rerun => entry.due.insert(RunReason::FORCE),
        Seed::CutRerun(carried) => entry.due.insert(RunReason::CUT_RERUN | carried),
        Seed::WaitingInput(newest, due) => {
            entry.newest = entry.newest.max(newest);
            entry.due.insert(due);
        }
        Seed::Reflow(stamp) => {
            entry.due.insert(RunReason::REFLOW);
            entry.carry = entry.carry.max(stamp);
        }
    }
    entry.writers.union(writers);
    // The writer check: a node whose lineage already wrote on the chain does not run on it, so a
    // loop through creation is cut like any other (spec §7.4).
    if writers.contains(node.identity().writer) {
        entry.due.insert(RunReason::CUT);
    }
    // A seed heads its own chain, so a cut it decides names the seeded node as written (spec §12).
    entry.origin.get_or_insert(node.identity().site);
    hold(entry, framed)
}

/// Holds a seeded entry whose children are still to be framed: framing comes after the node's lock
/// is released, and a run taking the entry before then would release children not waiting yet.
fn hold(entry: &mut OpenEntry, framed: Option<Readers>) -> Option<Readers> {
    let framed: Option<Readers> = framed.filter(|readers: &Readers| !readers.is_empty());
    if framed.is_some() {
        entry.due.insert(RunReason::FRAMING);
    }
    framed
}

/// Frames the children a seed holds its entry for; true if it held it.
fn frame_held(
    node: &NodeRef,
    created: Option<Readers>,
    window: &Arc<PropagationWindow>,
    work: &mut AfterUnlock,
) -> bool {
    let Some(readers) = created else {
        return false;
    };
    frame_below(vec![(node.clone(), readers)], window, work);
    true
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::{DerivedHandle, SourceHandle};
    use crate::api::options::batches;
    use crate::api::options::{Options, Policies};
    use crate::engine::fixtures::source_with;
    use crate::engine::fixtures::{SITE, source};
    use crate::engine::graph::ids::{self, RunId};
    use crate::engine::graph::scheduling::run_slot::ServedList;
    use crate::engine::graph::scope::Scope;
    use crate::engine::graph::visible_state::phase;
    use crate::engine::run::control::RunControl;
    use crate::expand::capture::Captured;
    use crate::expand::create::{derived, node_handle_of};
    use crate::expand::options::DefaultComparator;

    fn cause(message: &str) -> Arc<Failure> {
        Arc::new(Failure::new(message, SITE))
    }

    /// Fails `node` through `causes` and says how many failures it logged.
    fn fail(node: &dyn AnyNode, sched: &mut SchedulingState, causes: &[&Arc<Failure>]) -> usize {
        let mut work: AfterUnlock = AfterUnlock::default();
        fail_by_parents(node, sched, causes.iter().map(|cause: &&Arc<Failure>| Arc::clone(cause)).collect(), &mut work);
        let logged: usize = work.diags.len();
        drain(&mut work);
        logged
    }

    #[test]
    fn a_failure_through_the_parents_is_kept_while_its_causes_stay_the_same() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
        let (a, b): (Arc<Failure>, Arc<Failure>) = (cause("a"), cause("b"));
        assert_eq!(fail(erased.as_node(), &mut sched, &[&a]), 1);
        let first: Arc<Failure> = erased.visible_state().error().expect("failed");
        assert!(erased.visible_state().has_failed() && !erased.visible_state().failed_by_itself());
        // The same causes again: the same failure, logged no more.
        assert_eq!(fail(erased.as_node(), &mut sched, &[&a]), 0);
        assert!(Arc::ptr_eq(&first, &erased.visible_state().error().expect("kept")));
        // Other causes, more of them, or fewer, are another failure.
        assert_eq!(fail(erased.as_node(), &mut sched, &[&b]), 1);
        assert!(!Arc::ptr_eq(&first, &erased.visible_state().error().expect("failed again")));
        assert_eq!(fail(erased.as_node(), &mut sched, &[&b, &a]), 1);
        assert_eq!(erased.visible_state().error().expect("failed").causes.len(), 2);
        assert_eq!(fail(erased.as_node(), &mut sched, &[&b]), 1, "a cause fewer");
        // One whose parents fail it no more, or that failed by itself, is failed anew by the same causes.
        erased.visible_state().body_begins();
        assert!(erased.visible_state().error().is_none(), "a run begins as they fail it no more");
        assert_eq!(fail(erased.as_node(), &mut sched, &[&b]), 1, "pending, no longer failed");
        erased.parents_recovered();
        erased.visible_state().fail(cause("its own"));
        assert_eq!(fail(erased.as_node(), &mut sched, &[&b]), 1);
        assert!(erased.visible_state().failed_by_itself(), "its own failure goes on beneath");
        assert_eq!(erased.visible_state().error().expect("failed").message, "parent failed");
        drop(node);
    }

    #[test]
    fn a_parent_is_changed_when_it_took_a_stamp_after_the_start_of_the_last_run() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
        let input: SourceHandle<u32> = source();
        let reader: DerivedHandle<u32> = derived(
            &SITE,
            &[node_handle_of(&input)],
            &Captured::default(),
            0,
            || 0,
            Options::new(Policies::new()),
            |_: DefaultComparator<u32>| None,
        );
        let erased: NodeRef = reader.node.erased();
        let before: Stamp = ids::now();
        assert!(!parents_changed_since(&erased, before), "nothing written");
        input.set(1);
        let after: Stamp = ids::now();
        assert!(parents_changed_since(&erased, before));
        assert!(!parents_changed_since(&erased, after), "a change at the start of the run is the run's own");
        drop((reader, input));
    }

    #[test]
    fn an_entry_carries_the_nodes_version_only_if_a_run_published_it_after_the_entry_changed() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let scope: Arc<Scope> = Scope::new();
        let (s1, s2, s3, s4): (Stamp, Stamp, Stamp, Stamp) =
            (ids::next_stamp(), ids::next_stamp(), ids::next_stamp(), ids::next_stamp());
        erased.visible_state().version.store(s3, Ordering::SeqCst);
        let carried = |newest: Stamp, carry: Stamp| -> Stamp {
            let mut entry: OpenEntry = OpenEntry::new(PropagationWindow::root(&scope));
            (entry.newest, entry.carry) = (newest, carry);
            entry_carry(erased.as_node(), &entry)
        };
        assert_eq!(carried(s1, s2), s3, "published after the change");
        assert_eq!(carried(Stamp::NONE, s2), s2, "no change of its own");
        assert_eq!(carried(s3, s2), s2, "published with the change");
        assert_eq!(carried(s4, s2), s2, "the change is newer");
        assert_eq!(carried(s1, s4), s4, "its own carry is newer");
    }

    #[test]
    fn a_whole_batches_node_starts_once_an_propagation_window_is_ready_and_none_it_waited_for_is_left() {
        let whole: SourceHandle<u32> = source_with(Policies::new().batches(batches::WHOLE));
        let partial: SourceHandle<u32> = source();
        let (whole, partial): (NodeRef, NodeRef) = (whole.node.erased(), partial.node.erased());
        let scope: Arc<Scope> = Scope::new();
        let entry = |sched: &mut SchedulingState, due: RunReason, waiting: bool| {
            let mut entry: OpenEntry = OpenEntry::new(PropagationWindow::root(&scope));
            entry.due = due;
            if waiting {
                entry.owed_releases.add(0);
            }
            let id: PropagationWindowId = entry.window.id;
            sched.body_run_state().entries.get_or_insert_with(id, || entry);
        };
        let run = |node: &NodeRef, setup: &dyn Fn(&mut SchedulingState)| -> (usize, bool) {
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            setup(&mut sched);
            let mut work: AfterUnlock = AfterUnlock::default();
            queue_whole(node, &mut sched, &mut work);
            let started: usize = work.spawns.len();
            work.spawns.clear();
            drain(&mut work);
            (started, sched.queued)
        };
        let ready = |s: &mut SchedulingState| entry(s, RunReason::RUNNABLE, false);
        assert_eq!(run(&whole, &ready), (1, true), "a propagation window ready");
        assert_eq!(run(&partial, &ready), (0, false), "a node that runs on partial batches starts as it is ready");
        assert_eq!(run(&whole, &|_: &mut SchedulingState| {}), (0, false), "nothing ready");
        assert_eq!(
            run(&whole, &|s: &mut SchedulingState| entry(s, RunReason::FIRST, false)),
            (0, false),
            "a propagation window not decided"
        );
        assert_eq!(
            run(&whole, &|s: &mut SchedulingState| {
                ready(s);
                s.body_run_state().run_in_flight = Some(RunSlot::new(
                    RunId::NONE,
                    Arc::new(RunControl::new(Arc::downgrade(&whole), None, Scope::new())),
                    ServedList::new(),
                    false,
                ));
            }),
            (0, false),
            "a run in flight"
        );
        assert_eq!(
            run(&whole, &|s: &mut SchedulingState| {
                ready(s);
                s.queued = true;
            }),
            (0, true),
            "a run queued"
        );
        let waiting = |s: &mut SchedulingState| {
            ready(s);
            entry(s, RunReason::empty(), true);
        };
        assert_eq!(run(&whole, &waiting), (0, false), "a propagation window still on its way");
        let given_up = |s: &mut SchedulingState| {
            waiting(s);
            s.body_run_state().whole_deferred = WHOLE_PROPAGATION_WINDOWS_BOUND;
        };
        assert_eq!(run(&whole, &given_up), (1, true), "waited past the bound");
    }

    /// Opens an entry of a new propagation window in `sched`, with what makes its node due and the newest change it
    /// saw.
    fn open(sched: &mut SchedulingState, due: RunReason, newest: Stamp, waiting: bool) -> PropagationWindowId {
        let mut entry: OpenEntry = OpenEntry::new(PropagationWindow::root(&Scope::new()));
        entry.due = due;
        entry.newest = newest;
        if waiting {
            entry.owed_releases.add(0);
        }
        let id: PropagationWindowId = entry.window.id;
        sched.body_run_state().entries.get_or_insert_with(id, || entry);
        id
    }

    fn a_run(node: &NodeRef) -> RunSlot {
        RunSlot::new(
            RunId::NONE,
            Arc::new(RunControl::new(Arc::downgrade(node), None, Scope::new())),
            ServedList::new(),
            false,
        )
    }

    use crate::engine::fixtures::{reader_of, reader_with};

    #[test]
    fn a_node_whose_parent_failed_is_failed_and_its_run_in_flight_goes_on() {
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_of(&input);
        let (input_node, node): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        input_node.visible_state().fail(Failure::new("parent", SITE));
        assert!(input_node.stabilize().is_some());
        for restarting in [false, true] {
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            let window: PropagationWindowId = open(&mut sched, RunReason::empty(), Stamp::NONE, false);
            let mut slot: RunSlot = a_run(&node);
            slot.restart = restarting;
            sched.body_run_state().run_in_flight = Some(slot);
            let ran: Stamp = ids::next_stamp();
            sched.body_run_state().ran_at = ran;
            let mut work: AfterUnlock = AfterUnlock::default();
            assert!(!decide(&node, &mut sched, window, &mut work));
            assert!(
                node.visible_state().has_failed() && sched.body_run_state().entries.get(&window).is_none(),
                "failed, and its propagation window settled"
            );
            assert_eq!(sched.body_run_state().run_in_flight.as_ref().expect("in flight").restart, restarting);
            assert_eq!(sched.body_run_state().ran_at, ran, "the run that goes on is its last");
            assert!(work.wakes.is_empty(), "nothing wakes it");
            drain(&mut work);
            node.parents_recovered();
        }
    }

    #[test]
    fn a_parents_failure_leaves_no_last_run_where_it_prevents_a_run_no_stamp_would_ask_for_again() {
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_of(&input);
        let (input_node, node): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        input_node.visible_state().fail(Failure::new("parent", SITE));
        assert!(input_node.stabilize().is_some());
        // (what the entry is due for) -> whether the last run is forgotten
        for (due, forgotten) in [
            (RunReason::empty(), false),
            (RunReason::CUT_RERUN, false),
            (RunReason::REFLOW, true),
            (RunReason::FORCE, true),
        ] {
            let ran: Stamp = ids::next_stamp();
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            sched.body_run_state().ran_at = ran;
            let window: PropagationWindowId = open(&mut sched, due, Stamp::NONE, false);
            let mut work: AfterUnlock = AfterUnlock::default();
            assert!(!decide(&node, &mut sched, window, &mut work));
            assert_eq!(sched.body_run_state().ran_at == ran, !forgotten, "{due:?}");
            drain(&mut work);
            node.parents_recovered();
        }
    }

    #[test]
    fn a_refused_entry_carries_on_to_its_rerun_the_reasons_a_parents_failure_does_not_cancel() {
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_of(&input);
        let node: NodeRef = reader.node.erased();
        // (what the refused entry is due for, besides the refusal) -> what its rerun carries on
        for (due, carried) in [
            (RunReason::empty(), RunReason::empty()),
            (RunReason::CUT_RERUN, RunReason::empty()),
            (RunReason::REFLOW, RunReason::REFLOW),
            (RunReason::FORCE | RunReason::CUT_RERUN, RunReason::FORCE),
        ] {
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            let window: PropagationWindowId = open(&mut sched, due | RunReason::CUT, Stamp::NONE, false);
            let mut work: AfterUnlock = AfterUnlock::default();
            assert!(!decide(&node, &mut sched, window, &mut work));
            assert_eq!(work.cut_reruns[0].reasons_outlasting_a_failure, carried, "{due:?}");
            work.cut_reruns.clear();
            drain(&mut work);
        }
    }

    #[test]
    fn input_that_waits_comes_back_for_the_reasons_it_was_due_for() {
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_of(&input);
        let node: NodeRef = reader.node.erased();
        let (older, newer): (Stamp, Stamp) = (ids::next_stamp(), ids::next_stamp());
        // (what the entry is due for, whether it brings a change since the run started)
        for (due, changed) in [
            (RunReason::empty(), true),
            (RunReason::FORCE, false),
            (RunReason::CUT_RERUN, false),
            (RunReason::CUT_RERUN | RunReason::REFLOW, false),
            (RunReason::CUT_RERUN, true),
            (RunReason::REFLOW, false),
        ] {
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            sched.body_run_state().ran_at = newer;
            sched.body_run_state().run_in_flight = Some(RunSlot { protected: true, ..a_run(&node) });
            let newest: Stamp = if changed { ids::next_stamp() } else { older };
            let window: PropagationWindowId = open(&mut sched, due, newest, false);
            let mut work: AfterUnlock = AfterUnlock::default();
            assert!(!decide(&node, &mut sched, window, &mut work));
            settle_input_that_waited(&node, &mut sched, &mut work);
            assert!(
                sched.body_run_state().entries.contains_key(&window),
                "it settled before the run released: {due:?}"
            );
            sched.body_run_state().run_in_flight.as_ref().expect("the run").control.set_first_release_done();
            settle_input_that_waited(&node, &mut sched, &mut work);
            let slot: RunSlot = sched.body_run_state().run_in_flight.take().expect("it is not superseded");
            assert!(!slot.restart && !sched.body_run_state().entries.contains_key(&window), "it settled: {due:?}");
            let waited: &WaitingInput = &slot.waiting_input[0];
            let child: Arc<PropagationWindow> = PropagationWindow::child(&waited.window);
            open_seeded_entry(
                &node,
                &mut sched,
                &child,
                &waited.writers,
                Seed::WaitingInput(waited.newest, waited.due),
            );
            let entry: &mut OpenEntry = sched.body_run_state().entries.get_mut(&child.id).expect("its rerun's entry");
            assert_eq!((entry.due - RunReason::FRAMING, entry.newest), (due, newest), "{due:?} {changed}");
            entry.due.remove(RunReason::FRAMING);
            // A run that started on the change absorbs it, and the node reruns only for the other reasons.
            sched.body_run_state().ran_at = ids::next_stamp();
            assert_eq!(decide(&node, &mut sched, child.id, &mut work), !due.is_empty(), "{due:?} {changed}");
            drain(&mut work);
        }
    }

    #[test]
    fn a_node_whose_parents_recovered_reruns_only_if_its_last_run_does_not_stand_or_a_parent_changed_since() {
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_of(&input);
        let node: NodeRef = reader.node.erased();
        let ran: Stamp = ids::now();
        input.set(1);
        // (its parents failed it, it failed by itself, a run of it goes on, when it ran, its parent having changed after
        // the first) -> whether it is forced to run
        let now: Stamp = ids::now();
        for (by_parents, by_itself, in_flight, ran_at, forced) in [
            (true, false, false, Stamp::NONE, true),
            (true, false, false, ran, true),
            (true, false, false, now, false),
            (true, false, true, now, false),
            (true, true, false, now, true),
            (true, true, true, now, false),
            (true, false, true, ran, true),
            (false, true, false, Stamp::NONE, false),
        ] {
            if by_itself {
                node.visible_state().fail(Failure::new("its own", SITE));
            }
            if by_parents {
                node.parents_failed(cause("parent failed"));
            }
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            sched.body_run_state().ran_at = ran_at;
            sched.body_run_state().run_in_flight = in_flight.then(|| a_run(&node));
            let window: PropagationWindowId = open(&mut sched, RunReason::empty(), Stamp::NONE, false);
            let mut work: AfterUnlock = AfterUnlock::default();
            let queued: bool = decide(&node, &mut sched, window, &mut work);
            let case: String = format!("{by_parents} {by_itself} {in_flight} {ran_at:?} {forced}");
            assert_eq!(queued, forced && !in_flight, "{case}");
            let superseded: bool = sched.run_slot().is_some_and(|slot: &RunSlot| slot.restart);
            assert_eq!(superseded, forced && in_flight, "{case}");
            // Its rerun ends the failure of its parents as it begins, unless a run goes on until then.
            let fails_still: bool = by_parents && forced && !in_flight;
            assert_eq!(node.visible_state().inherits_a_failure(), fails_still, "{case}");
            assert_eq!(sched.body_run_state().entries.get(&window).is_some(), forced, "{case}");
            if forced {
                let due: RunReason = sched.body_run_state().entries.get(&window).expect("kept").due;
                assert!(due.contains(RunReason::FORCE | RunReason::RUNNABLE), "{case}");
            } else {
                assert!(!node.visible_state().inherits_a_failure(), "restored: {case}");
                assert_eq!(node.visible_state().has_failed(), by_itself, "{case}");
            }
            work.spawns.clear();
            work.wakes.clear();
            drain(&mut work);
            node.parents_recovered();
            node.visible_state().succeed(phase::FAILED);
        }
    }

    #[test]
    fn a_change_no_newer_than_the_start_of_the_last_run_does_not_make_a_node_due() {
        let input: SourceHandle<u32> = source();
        let node: NodeRef = input.node.erased();
        let at: Stamp = ids::next_stamp();
        for (newest, due) in [(at, false), (ids::next_stamp(), true)] {
            let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
            sched.body_run_state().ran_at = at;
            let window: PropagationWindowId = open(&mut sched, RunReason::empty(), newest, false);
            let mut work: AfterUnlock = AfterUnlock::default();
            assert_eq!(decide(&node, &mut sched, window, &mut work), due, "{newest:?}");
            assert_eq!(sched.body_run_state().entries.get(&window).is_some(), due);
            work.spawns.clear();
            drain(&mut work);
        }
    }

    #[test]
    fn a_whole_batches_node_waits_for_an_propagation_window_on_its_way_only_while_it_has_no_run_and_for_a_bounded_time()
    {
        let whole: SourceHandle<u32> = source_with(Policies::new().batches(batches::WHOLE));
        let node: NodeRef = whole.node.erased();
        let decided = |sched: &mut SchedulingState| -> (bool, usize) {
            let window: PropagationWindowId = open(sched, RunReason::FIRST, Stamp::NONE, false);
            let mut work: AfterUnlock = AfterUnlock::default();
            let queued: bool = decide(&node, sched, window, &mut work);
            let bounded: usize = work
                .diags
                .iter()
                .filter(|diag: &&DiagnosticAfterUnlock| {
                    matches!(diag, DiagnosticAfterUnlock::WholePropagationWindowsBound { .. })
                })
                .count();
            work.spawns.clear();
            drain(&mut work);
            (queued, bounded)
        };
        // Another propagation window is still on its way: it waits, and counts it.
        let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
        open(&mut sched, RunReason::empty(), Stamp::NONE, true);
        assert_eq!(decided(&mut sched), (false, 0));
        assert_eq!(sched.body_run_state().whole_deferred, 1);
        // Past the bound it runs on what is ready, and says so.
        sched.body_run_state().whole_deferred = WHOLE_PROPAGATION_WINDOWS_BOUND - 1;
        assert_eq!(decided(&mut sched), (true, 1));
        // Nothing is on its way: it runs, and counts nothing.
        let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
        assert_eq!(decided(&mut sched), (true, 0));
        assert_eq!(sched.body_run_state().whole_deferred, 0);
        // A run in flight is the one the propagation window waits for, and counts nothing.
        let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
        open(&mut sched, RunReason::empty(), Stamp::NONE, true);
        sched.body_run_state().run_in_flight = Some(a_run(&node));
        assert_eq!(decided(&mut sched), (false, 0));
        assert_eq!(sched.body_run_state().whole_deferred, 0);
    }

    #[test]
    fn a_failure_by_a_ghost_parent_is_the_one_its_error_names_for_that_parents_site_alone() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let (site, other): (&'static Site, &'static Site) = (&SITE, &crate::engine::fixtures::OTHER_SITE);
        let first: Arc<Failure> = disposed(erased.as_node(), site);
        assert_eq!((first.message.as_str(), first.site), (DISPOSED, *site));
        assert!(!Arc::ptr_eq(&first, &disposed(erased.as_node(), site)), "its error names none yet");
        let nested: Arc<Failure> = Arc::new(Failure { causes: vec![cause("deeper")], ..Failure::new(DISPOSED, *site) });
        let other_message: Arc<Failure> = Arc::new(Failure::new("another", *site));
        let other_site: Arc<Failure> = Arc::new(Failure::new(DISPOSED, *other));
        erased.visible_state().fail(Failure {
            causes: vec![nested, other_message, other_site, first.clone()],
            ..Failure::new("parent failed", *erased.identity().site)
        });
        assert!(Arc::ptr_eq(&first, &disposed(erased.as_node(), site)), "the failure its error names");
        let again: Arc<Failure> = disposed(erased.as_node(), other);
        assert_eq!(again.site, *other, "the one of the other site");
        erased.visible_state().fail(Failure {
            causes: vec![Arc::new(Failure { causes: vec![cause("deeper")], ..Failure::new(DISPOSED, *site) })],
            ..Failure::new("parent failed", *erased.identity().site)
        });
        assert!(
            !Arc::ptr_eq(&first, &disposed(erased.as_node(), site)),
            "a cause with causes of its own is no ghost's"
        );
        erased.visible_state().fail(Failure {
            causes: vec![Arc::new(Failure::new("another", *site))],
            ..Failure::new("parent failed", *erased.identity().site)
        });
        assert_eq!(disposed(erased.as_node(), site).message, DISPOSED, "a cause with another message is no ghost's");
    }

    #[test]
    fn framing_opens_an_entry_in_a_child_of_the_parent_unless_either_is_a_ghost() {
        let window: Arc<PropagationWindow> = PropagationWindow::root(&Scope::new());
        for (ghost_parent, ghost_child) in [(false, false), (true, false), (false, true), (true, true)] {
            let input: SourceHandle<u32> = source();
            let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_of(&input);
            let (parent, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
            if ghost_parent {
                parent.visible_state().phase.fetch_or(phase::GHOST, Ordering::SeqCst);
            }
            if ghost_child {
                child.visible_state().phase.fetch_or(phase::GHOST, Ordering::SeqCst);
            }
            let framed: Option<Readers> =
                frame_child(parent.as_node(), SubNode::NODE, &child, &mut child.scheduling().lock(), &window);
            let opened: bool = child.scheduling().lock().body_run_state().entries.get(&window.id).is_some();
            assert_eq!(opened, !ghost_parent && !ghost_child, "parent a ghost: {ghost_parent}, child: {ghost_child}");
            assert_eq!(framed.is_some(), opened);
            // Not a parent of the other way round.
            assert!(
                frame_child(child.as_node(), SubNode::NODE, &parent, &mut parent.scheduling().lock(), &window)
                    .is_none()
            );
            drop(framed);
        }
    }

    /// Releases `parent`'s children in `window` with `stamp`, counted or not, and says what started and what opened.
    fn release(
        parent: &NodeRef,
        child: &NodeRef,
        window: &Arc<PropagationWindow>,
        stamp: Stamp,
        counted: bool,
    ) -> (usize, bool) {
        let mut work: AfterUnlock = AfterUnlock::default();
        let carry: Carry<'_> = Carry { stamp, since: stamp, uncounted: (!counted).then_some(window) };
        let readers: Readers = parent.scheduling().readers(&SubNodesChanged::Every);
        release_children(parent.as_node(), readers, window.id, carry, &WriterSet::new(), None, &mut work);
        let started: usize = work.spawns.len();
        work.spawns.clear();
        drain(&mut work);
        (started, child.scheduling().lock().body_run_state().entries.get(&window.id).is_some())
    }

    #[test]
    fn an_uncounted_release_opens_an_entry_only_for_a_change_the_child_has_not_seen_or_a_failure_it_sees() {
        use crate::api::options::resilience;
        let window = || -> Arc<PropagationWindow> { PropagationWindow::root(&Scope::new()) };
        // A change newer than the child's last run starts it.
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) =
            reader_with(&input, resilience::COMPLETE);
        let (parent, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        input.set(1);
        let newer: Stamp = parent.visible_state().version.load(Ordering::SeqCst);
        child.scheduling().lock().queued = false; // the write queued it
        assert_eq!(release(&parent, &child, &window(), newer, false), (1, true));
        // One its last run saw already opens nothing, and nor does no change at all.
        child.scheduling().lock().body_run_state().ran_at = ids::next_stamp();
        assert_eq!(release(&parent, &child, &window(), newer, false), (0, false));
        assert_eq!(release(&parent, &child, &window(), Stamp::NONE, false), (0, false));
        // A ghost is left to its disposal.
        child.scheduling().lock().body_run_state().ran_at = Stamp::NONE;
        child.visible_state().phase.fetch_or(phase::GHOST, Ordering::SeqCst);
        assert_eq!(release(&parent, &child, &window(), newer, false), (0, false));
        drop(reader);
        // A child that fails through its parents sees a parent's failure with no change to carry.
        for (resilience, fails) in [(resilience::COMPLETE, false), (resilience::NONE, true)] {
            let input: SourceHandle<u32> = source();
            let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) = reader_with(&input, resilience);
            let (parent, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
            parent.visible_state().fail(Failure::new("parent", SITE));
            assert!(parent.stabilize().is_some());
            release(&parent, &child, &window(), Stamp::NONE, false);
            assert_eq!(child.visible_state().has_failed(), fails);
        }
    }

    #[test]
    fn an_uncounted_release_takes_the_entry_framing_opened_and_keeps_what_it_waits_for() {
        let window: Arc<PropagationWindow> = PropagationWindow::root(&Scope::new());
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (DerivedHandle<u32>, tokio::runtime::Runtime) =
            reader_with(&input, crate::api::options::resilience::COMPLETE);
        let (parent, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        drop(frame_child(parent.as_node(), SubNode::NODE, &child, &mut child.scheduling().lock(), &window));
        input.set(1);
        let newer: Stamp = parent.visible_state().version.load(Ordering::SeqCst);
        child.scheduling().lock().queued = false; // the write queued it
        assert_eq!(
            release(&parent, &child, &window, newer, false),
            (0, true),
            "it still waits for the counted release"
        );
        let entry_newest: Stamp =
            child.scheduling().lock().body_run_state().entries.get(&window.id).expect("kept").newest;
        assert_eq!(entry_newest, newer, "and took the change");
        // Its writers join the entry's, though no change comes with them.
        let writer: crate::engine::graph::ids::WriterId =
            crate::engine::graph::ids::WriterId::node(parent.identity().id);
        let mut work: AfterUnlock = AfterUnlock::default();
        let carry: Carry<'_> = Carry { stamp: Stamp::NONE, since: Stamp::NONE, uncounted: Some(&window) };
        let writers: WriterSet = WriterSet::new().with(Some(writer));
        let readers: Readers = parent.scheduling().readers(&SubNodesChanged::Every);
        release_children(parent.as_node(), readers, window.id, carry, &writers, None, &mut work);
        work.spawns.clear();
        drain(&mut work);
        assert!(
            child.scheduling().lock().body_run_state().entries.get(&window.id).expect("kept").writers.contains(writer)
        );
        assert_eq!(release(&parent, &child, &window, newer, true), (1, true), "the counted release starts it");
    }
}
