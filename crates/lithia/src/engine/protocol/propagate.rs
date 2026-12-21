// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Framing, releases and deciding an entry: run, settle, join a run, or cut (spec §7.1–§7.4).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::api::options::resilience::{Fails, Resilience};
use crate::engine::diag::Diag;
use crate::engine::graph::epoch::Epoch;
use crate::engine::graph::header::{Header, phase};
use crate::engine::graph::ids::{EpochId, NodeId, Stamp};
use crate::engine::graph::node::{Children, NodeRef, Parents};
use crate::engine::graph::sched::entries::{Entry, RunReason};
use crate::engine::graph::sched::run_slot::{Served, ServedList, merge_served};
use crate::engine::graph::sched::{RunSchedule, Sched, SchedGuard};
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::SubNodeRecord;
use crate::engine::protocol::after_unlock::{AfterUnlock, Release, drain, wake_gated};
use crate::engine::sync::MutexGuard;
use crate::{Failure, Site, State};

/// Failures of a node's parents that fail it in turn.
pub(super) type Causes = Vec<Arc<Failure>>;

/// A writer the writer check refused in `epoch`: it reruns once the epoch has settled, leaving
/// alone what it wrote on the chain (spec §7.4).
pub(super) struct CutRerun {
    pub(super) node: crate::engine::graph::node::WeakNodeRef,
    pub(super) epoch: std::sync::Weak<Epoch>,
    pub(super) writers: WriterSet,
}

/// Opens an entry on every node downstream of `root` in `epoch`, through `children`, the subscribers
/// its obligation captured, so each wait counted here is one its parent's release will meet.
pub(crate) fn frame(root: &Header, children: &[NodeRef], epoch: &Arc<Epoch>, work: &mut AfterUnlock) {
    let mut stack: Vec<(NodeRef, Children)> = Vec::new();
    for child in children {
        if let Some(grandchildren) = frame_child(root, child, epoch) {
            stack.push((child.clone(), grandchildren));
        }
    }
    // Below the first level each node is held once, taken from its parent's subscriber list: on
    // the stack while its children are framed, then in `keep` until the step's drain, after every
    // lock is released (spec §11.4, step 4).
    while let Some((parent, children)) = stack.pop() {
        for child in children {
            match frame_child(parent.header(), &child, epoch) {
                Some(grandchildren) => stack.push((child, grandchildren)),
                None => work.keep.push(child),
            }
        }
        work.keep.push(parent);
    }
}

/// Frames `child` of `parent` in `epoch` unless either is a ghost; the child's subscribers, to frame
/// next, if this opened its entry and no run of its own still owes the epoch.
#[inline(always)]
pub(super) fn frame_child(parent: &Header, child: &NodeRef, epoch: &Arc<Epoch>) -> Option<Children> {
    let header: &Header = child.header();
    let mut guard: SchedGuard<'_> = header.lock_sched();
    let sched: &mut Sched = &mut guard;
    match header.parent_index(parent.id) {
        None => None,
        // A ghost parent's release may have gone by already; disposal reruns its survivors.
        Some(_) if header.is_ghost() || parent.is_ghost() => None,
        Some(index) => {
            let (entry, framed): (&mut Entry, Option<Children>) = sched.open_entry(epoch);
            entry.waiting.add(index);
            entry.due.remove(RunReason::RUNNABLE);
            framed
        }
    }
}

/// Reruns a cut writer in a child of the settled epoch, as a forced rerun on the chain without
/// itself, leaving alone what it wrote there; one cut again reruns once more, with more left alone.
pub(super) fn rerun_cut(rerun: CutRerun) {
    let (Some(node), Some(parent)) = (rerun.node.upgrade(), rerun.epoch.upgrade()) else {
        return;
    };
    let header: &Header = node.header();
    if header.is_ghost() {
        return;
    }
    let epoch: Arc<Epoch> = Epoch::child(&parent);
    header.lock_sched().creations_mut().suppress_in.push(parent.clone());
    let mut work: AfterUnlock = AfterUnlock::default();
    let held: bool = seed(&node, &epoch, &rerun.writers.without(Some(header.writer)), Seed::Rerun, &mut work);
    let holds: [(NodeId, EpochId); 1] = [(header.id, epoch.id)];
    evaluate(&node, if held { &holds } else { &[] }, &mut work);
    work.keep.push(node);
    drop(parent);
    drain(work);
    epoch.close_token();
}

/// The change a release carries, and whether its children were counted for it (spec §7.2).
#[derive(Clone, Copy)]
pub(super) struct Carry<'a> {
    /// Change stamp to compare against each child's last run, or 0.
    pub(super) stamp: Stamp,
    /// `None` if each child waits on it; else its epoch, in which an uncounted release opens entries
    /// only for a change, so it holds the epoch where a counted one names it by id.
    pub(super) uncounted: Option<&'a Arc<Epoch>>,
}

/// Releases each of `children` that waits on `from` in `epoch`, once; an uncounted release reaches
/// every child it carries a change to, or that still owes an epoch through a run (spec §7.2, Releasing).
pub(super) fn release_children(
    from: NodeId,
    children: Children,
    epoch: EpochId,
    carry: Carry<'_>,
    writers: &WriterSet,
    origin: Option<&'static Site>,
    work: &mut AfterUnlock,
) {
    for child in children {
        let queued: bool = {
            let header: &Header = child.header();
            let mut guard: SchedGuard<'_> = header.lock_sched();
            let sched: &mut Sched = &mut guard;
            let index: Option<usize> = header.parent_index(from);
            // A child that reads only some of a parent's sub-nodes takes only their change (spec §7.6).
            let stamp: Stamp = match (header.sub_nodes.as_deref(), index) {
                (Some(sub_nodes), Some(index)) => {
                    sub_nodes.stamp_for(index, carry.stamp, sched.body_run_state().ran_at)
                }
                _ => carry.stamp,
            };
            let entry: Option<&mut Entry> =
                match (index, carry.uncounted) {
                    (None, _) => None,
                    (Some(index), None) => sched.body_run_state().entries.get_mut(&epoch).and_then(
                        |entry: &mut Entry| -> Option<&mut Entry> { entry.waiting.take(index).then_some(entry) },
                    ),
                    // Uncounted: an entry framing opened takes the change but keeps its counted waits.
                    (Some(_), Some(_)) if sched.body_run_state().entries.contains_key(&epoch) => {
                        sched.body_run_state().entries.get_mut(&epoch)
                    }
                    // Opens an entry for a change the child has not seen, and for one its last run absorbed:
                    // `decide` joins that to a run still owing an epoch or, once the run has released, settles
                    // it with the child's newer version, so the child's own children test it (spec §7.2,
                    // Settling unchanged). It also opens one for a parent's failure or recovery, which a
                    // child under `resilience: PARTIAL` or `NONE` sees (spec §9.2). A ghost, which framing
                    // skips too, is left to disposal.
                    (Some(_), Some(opens))
                        if !header.is_ghost()
                            && (stamp > sched.body_run_state().ran_at
                                || (stamp.is_some()
                                    && (sched.body_run_state().owes_any()
                                        || header.version.load(Ordering::SeqCst) > stamp))
                                || !matches!(header.shape.resilience.0, Fails::Never)) =>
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
                if entry.writers.contains(header.writer) {
                    entry.due.insert(RunReason::CUT);
                }
                entry.is_undecided() && decide(&child, sched, epoch, work)
            } else {
                false
            }
        };
        // Taken from a subscriber list and dropped with no lock held: a queued child goes to the
        // step's spawns as it is, any other to `keep`, which holds a last reference (spec §11.4, step 4).
        if queued {
            work.spawns.push(child);
        } else {
            work.keep(child);
        }
    }
}

/// The message of the failure a ghost parent under `disposed: FAIL` contributes to its children's (spec §9.2).
const DISPOSED: &str = "parent disposed";

/// Failures of the parents that fail the node, if its resilience gives way to them: each parent's stabilized state and
/// error, which its readers see (spec §3.4, §9.2).
pub(super) fn parent_failures(node: &NodeRef, resilience: Resilience) -> Option<Causes> {
    let all: bool = match resilience.0 {
        Fails::Never => return None,
        Fails::WhenAny => false,
        Fails::WhenAll => true,
    };
    let header: &Header = node.header();
    let parents: MutexGuard<'_, Option<Parents>> = header.lock_parents()?;
    let list: &Parents = parents.as_ref()?;
    let mut causes: Causes = Vec::new();
    for parent in list {
        let parent_header: &Header = parent.header();
        match parent_header.state() {
            // Stabilized only under `disposed: FAIL`. The failure it contributes already is kept, so a failure that
            // holds again is the same one.
            State::Ghost => causes.push(disposed(header, parent_header.site)),
            State::Failed => causes.push(
                parent_header
                    .stabilized_error()
                    .unwrap_or_else(|| Arc::new(Failure::new("failed", *parent_header.site))),
            ),
            _ => {}
        }
    }
    let holds: bool = !causes.is_empty() && (!all || causes.len() == list.len());
    holds.then_some(causes)
}

/// The failure a ghost parent created at `site` contributes to `header`'s node: the one its error names already, if
/// any, else a new one (spec §9.2).
fn disposed(header: &Header, site: &'static Site) -> Arc<Failure> {
    let kept: Option<Arc<Failure>> = header.error().and_then(|error: Arc<Failure>| {
        error
            .causes
            .iter()
            .find(|cause: &&Arc<Failure>| cause.causes.is_empty() && cause.message == DISPOSED && cause.site == *site)
            .cloned()
    });
    kept.unwrap_or_else(|| Arc::new(Failure::new(DISPOSED, *site)))
}

/// Whether a parent's version or stabilized state or error, as the node reads it of that parent, is newer than
/// `ran_at`, the start of the node's last run (spec §7.6).
pub(super) fn parents_changed_since(node: &NodeRef, ran_at: Stamp) -> bool {
    let Some(parents) = node.header().lock_parents() else {
        return false;
    };
    let sub_nodes: Option<&SubNodeRecord> = node.header().sub_nodes.as_deref();
    parents.as_ref().is_some_and(|list: &Parents| {
        list.iter().enumerate().any(|(index, parent): (usize, &NodeRef)| {
            let changed: Stamp = parent.header().changed_or_stabilized();
            sub_nodes.map_or(changed, |sub_nodes: &SubNodeRecord| sub_nodes.stamp_for(index, changed, ran_at)) > ran_at
        })
    })
}

/// Epochs a `batches: WHOLE` node lets become ready while it waits before it runs on them anyway.
pub(crate) const WHOLE_EPOCHS_BOUND: u32 = 64;

/// Whether a `batches: WHOLE` node still waits for an epoch that has reached it to become ready.
pub(super) fn whole_epochs_wait(header: &Header, sched: &Sched) -> bool {
    header.shape.whole_batches()
        && sched.run_state().is_some_and(|runs: &RunSchedule| {
            runs.whole_deferred < WHOLE_EPOCHS_BOUND
                && runs.entries.values().any(|entry: &Entry| !entry.waiting.is_empty())
        })
}

/// Fails a node whose resilience gave way to its parents' failures (spec §9.2). A failure that holds again with the
/// same causes is the same failure: the node keeps it, so its error's readers do not rerun and it is logged once.
pub(super) fn fail_by_parents(header: &Header, sched: &mut Sched, causes: Causes, work: &mut AfterUnlock) {
    let same = |error: Arc<Failure>| -> bool {
        error.causes.len() == causes.len()
            && error.causes.iter().zip(&causes).all(|(was, is): (&Arc<Failure>, &Arc<Failure>)| Arc::ptr_eq(was, is))
    };
    if sched.failed_by_parents && header.phase() & phase::FAILED != 0 && header.error().is_some_and(same) {
        return;
    }
    let parent: String = causes.first().map(|cause: &Arc<Failure>| cause.message.clone()).unwrap_or_default();
    header.fail(Failure { causes, ..Failure::new("parent failed", *header.site) });
    sched.failed_by_parents = true;
    work.diags.push(Diag::ParentsFailed { site: header.site, parent });
}

/// Decides what a ready entry does: run, wait for the run in flight, or settle (spec §7.2). True if
/// it queued a run of `node`, which the caller then hands to `work.spawns`.
#[must_use]
pub(super) fn decide(node: &NodeRef, sched: &mut Sched, epoch: EpochId, work: &mut AfterUnlock) -> bool {
    let header: &Header = node.header();
    if header.is_ghost() {
        settle(node, sched, epoch, work);
        return false;
    }
    if sched.unseeded {
        return false;
    }
    let Some(entry) = sched.body_run_state().entries.get(&epoch) else {
        return false;
    };
    if entry.due.contains(RunReason::CUT) {
        work.diags.push(Diag::Cut { writer: header.site, is_unit: header.is_unit, written: entry.origin });
        work.cut_reruns.push(CutRerun {
            node: Arc::downgrade(node),
            epoch: Arc::downgrade(&entry.epoch),
            writers: entry.writers.clone(),
        });
        settle(node, sched, epoch, work);
        return false;
    }
    let mut force: bool = false;
    match parent_failures(node, header.shape.resilience) {
        Some(causes) => {
            fail_by_parents(header, sched, causes, work);
            // A run in flight would publish over the failure: it restarts, and the restart
            // finds the node failing in `start_run`.
            if let Some(slot) = sched.body_run_state().run.as_mut()
                && !slot.restart
            {
                slot.supersede(header.site, work);
                work.wakes.push(slot.shared.clone());
            }
            settle(node, sched, epoch, work);
            return false;
        }
        // Recovered: a change of state, which reruns the node only if it never ran or a parent changed,
        // as it reads that parent, since its last run; otherwise it is restored as it was, its error with
        // its failure cleared, as a success would (spec §3.4, §9.2).
        None if sched.failed_by_parents => {
            if !sched.body_run_state().ran_at.is_some() || parents_changed_since(node, sched.body_run_state().ran_at) {
                force = true;
            } else {
                header.succeed(phase::FAILED);
                sched.failed_by_parents = false;
            }
        }
        None => {}
    }
    let ran_at: Stamp = sched.body_run_state().ran_at;
    let Some(entry) = sched.body_run_state().entries.get_mut(&epoch) else {
        return false;
    };
    entry.due.set(RunReason::FORCE, force || entry.due.contains(RunReason::FORCE));
    let changed: bool = entry.newest > ran_at;
    if !(entry.due.intersects(RunReason::FIRST | RunReason::FORCE | RunReason::REFLOW) || changed) {
        if entry.newest.is_some() {
            // A run started after this change absorbed it: the epoch waits for its item, or its successor's.
            if join_run(node, sched, epoch, work) {
                return false;
            }
            // That run has released, or ended: the children test the node's current version.
            if let Some(entry) = sched.body_run_state().entries.get_mut(&epoch) {
                entry.carry = entry.carry.max(header.version.load(Ordering::SeqCst));
            }
        }
        settle(node, sched, epoch, work);
        return false;
    }
    entry.due.insert(RunReason::RUNNABLE);
    let waits_for_run: bool = entry.reflow_only(ran_at);
    let mut whole_wait: bool = whole_epochs_wait(header, sched);
    if whole_wait && sched.body_run_state().run.is_none() {
        // Input that never pauses would keep it waiting: past the bound it runs on what is ready.
        sched.body_run_state().whole_deferred += 1;
        if sched.body_run_state().whole_deferred >= WHOLE_EPOCHS_BOUND {
            work.diags.push(Diag::WholeEpochsBound { site: header.site });
            whole_wait = false;
        }
    }
    match sched.body_run_state().run.as_mut() {
        // Under `batches: WHOLE`, the last epoch to become ready starts the run (or `settle` does).
        None if whole_wait => false,
        None => {
            work.take_generation(sched);
            let queue: bool = !sched.queued;
            sched.queued = true;
            queue
        }
        Some(slot) => {
            // A run that protected another is not protected before its first item: the entry waits,
            // coalescing with any later ones, and supersedes it then, or runs after it ends.
            if !waits_for_run && !slot.restart && !slot.protected {
                slot.supersede(header.site, work);
                work.wakes.push(slot.shared.clone());
            }
            false
        }
    }
}

/// The last epoch a `batches: WHOLE` node waited for has left: the run a handover or the other
/// entries made due starts.
fn queue_whole(node: &NodeRef, sched: &mut Sched, work: &mut AfterUnlock) {
    if node.header().shape.whole_batches()
        && sched.body_run_state().run.is_none()
        && !sched.queued
        && !whole_epochs_wait(node.header(), sched)
        && (!sched.body_run_state().handover.is_empty()
            || sched.body_run_state().entries.values().any(|entry: &Entry| entry.due.contains(RunReason::RUNNABLE)))
    {
        work.take_generation(sched);
        sched.queued = true;
        work.spawns.push(node.clone());
    }
}

/// Hands an entry over to the run in flight, or to the handover a superseded run left, if that has not released yet:
/// it is released with the first item of that run or its successor, or when that run ends (spec §7.2). True if it did.
pub(super) fn join_run(node: &NodeRef, sched: &mut Sched, epoch: EpochId, work: &mut AfterUnlock) -> bool {
    let runs: &RunSchedule = sched.body_run_state();
    let owed: &ServedList = match runs.run.as_ref() {
        Some(slot) => &slot.served,
        None => &runs.handover,
    };
    if !owed.iter().any(|served: &Served| !served.released) {
        return false;
    }
    let Some(entry) = sched.body_run_state().entries.remove(&epoch) else {
        return false;
    };
    if sched.body_run_state().entries.is_empty() {
        sched.body_run_state().whole_deferred = 0;
    }
    wake_gated(sched, work);
    let carry: Stamp = entry_carry(node.header(), &entry);
    let Entry { epoch, writers, framed, .. } = entry;
    let record: Served = Served { epoch, writers, tokens: 1, released: false, carry, framed };
    let runs: &mut RunSchedule = sched.body_run_state();
    match runs.run.as_mut() {
        Some(slot) => merge_served(&mut slot.served, record),
        None => merge_served(&mut runs.handover, record),
    }
    queue_whole(node, sched, work);
    true
}

/// What a run taking `entry` releases with: its carry, raised to the node's version if a run published
/// that version after the entry's change, which it may have read (spec §7.2, Settling unchanged).
pub(super) fn entry_carry(header: &Header, entry: &Entry) -> Stamp {
    let version: Stamp = header.version.load(Ordering::SeqCst);
    if entry.newest.is_some() && version > entry.newest { entry.carry.max(version) } else { entry.carry }
}

/// Closes an entry without running; its children are released unless a run still owes them.
pub(super) fn settle(node: &NodeRef, sched: &mut Sched, epoch: EpochId, work: &mut AfterUnlock) {
    let Some(entry) = sched.body_run_state().entries.remove(&epoch) else {
        return;
    };
    if sched.body_run_state().entries.is_empty() {
        sched.body_run_state().whole_deferred = 0;
    }
    wake_gated(sched, work);
    queue_whole(node, sched, work);
    match sched.body_run_state().owed_mut(epoch) {
        Some(served) => {
            served.carry = served.carry.max(entry.carry);
            served.writers.union(&entry.writers);
            served.framed |= entry.framed;
        }
        None => {
            // A node stabilizes a changed state or error with the release (spec §7.6, State and error stamps).
            let stabilized: Stamp = node.header().stabilize();
            work.stabilized(node.header(), stabilized);
            work.release(Release {
                from: node.header().id,
                // The walk's reference may be the last; the release holds the node until it is carried out.
                hold: Some(node.clone()),
                children: sched.children(),
                epoch: entry.epoch.id,
                carry: entry.carry.max(stabilized),
                writers: entry.writers,
                origin: entry.origin,
                uncounted: (!entry.framed).then(|| entry.epoch.clone()),
            });
        }
    }
    work.closes.push(entry.epoch);
}

/// Decides every ready entry not yet marked runnable, once it lifts the holds in `held` its caller's
/// seeds took on this node's entries, their children framed (spec §7.2, Framing).
pub(super) fn evaluate(node: &NodeRef, held: &[(NodeId, EpochId)], work: &mut AfterUnlock) {
    let header: &Header = node.header();
    let mut guard: SchedGuard<'_> = header.lock_sched();
    let sched: &mut Sched = &mut guard;
    for (_, epoch) in held.iter().filter(|(id, _): &&(NodeId, EpochId)| *id == header.id) {
        if let Some(entry) = sched.body_run_state().entries.get_mut(epoch) {
            entry.due.remove(RunReason::FRAMING);
        }
    }
    let ready: Vec<EpochId> = sched
        .body_run_state()
        .entries
        .iter()
        .filter(|(_, entry): &(&EpochId, &Entry)| entry.is_undecided())
        .map(|(id, _): (&EpochId, &Entry)| *id)
        .collect();
    for epoch in ready {
        if sched.body_run_state().entries.contains_key(&epoch) && decide(node, sched, epoch, work) {
            work.spawns.push(node.clone());
        }
    }
}

/// How a node is seeded into an epoch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Seed {
    /// A new node's first run.
    First,
    /// A surviving child of a disposed node reruns.
    Rerun,
}

/// Seeds `node` in `epoch` and frames its children; true if it holds the entry until its caller
/// evaluates the node, which no other step may decide before the children are framed (spec §7.2, Framing).
pub(super) fn seed(
    node: &NodeRef,
    epoch: &Arc<Epoch>,
    writers: &WriterSet,
    kind: Seed,
    work: &mut AfterUnlock,
) -> bool {
    let header: &Header = node.header();
    // The writer check: a node whose lineage already wrote on the chain does not run on it, so a
    // loop through creation is cut like any other (spec §7.4).
    let cut: bool = writers.contains(header.writer);
    let created: Option<Children> = {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        if header.is_ghost() {
            return false;
        }
        if kind == Seed::First {
            sched.unseeded = false;
        }
        let (entry, framed): (&mut Entry, Option<Children>) = sched.open_entry(epoch);
        entry.due.insert(match kind {
            Seed::First => RunReason::FIRST,
            Seed::Rerun => RunReason::FORCE,
        });
        entry.writers.union(writers);
        if cut {
            entry.due.insert(RunReason::CUT);
        }
        // A seed heads its own chain, so a cut it decides names the seeded node as written (spec §12).
        entry.origin.get_or_insert(header.site);
        hold(entry, framed)
    };
    frame_held(header, created, epoch, work)
}

/// Seeds `node`'s reflow in `epoch` as `seed` does; true if it holds the entry.
pub(super) fn seed_reflow(
    node: &NodeRef,
    epoch: &Arc<Epoch>,
    chain: &WriterSet,
    stamp: Stamp,
    work: &mut AfterUnlock,
) -> bool {
    let header: &Header = node.header();
    let created: Option<Children> = {
        let mut guard: SchedGuard<'_> = header.lock_sched();
        let sched: &mut Sched = &mut guard;
        if header.is_ghost() {
            return false;
        }
        let cut: bool = chain.contains(header.writer);
        let (entry, framed): (&mut Entry, Option<Children>) = sched.open_entry(epoch);
        entry.due.insert(RunReason::REFLOW);
        entry.carry = entry.carry.max(stamp);
        entry.writers.union(chain);
        if cut {
            entry.due.insert(RunReason::CUT);
        }
        entry.origin.get_or_insert(header.site);
        hold(entry, framed)
    };
    frame_held(header, created, epoch, work)
}

/// Holds a seeded entry whose children are still to be framed: framing comes after the node's lock
/// is released, and a run taking the entry before then would release children not waiting yet.
fn hold(entry: &mut Entry, framed: Option<Children>) -> Option<Children> {
    let framed: Option<Children> = framed.filter(|children: &Children| !children.is_empty());
    if framed.is_some() {
        entry.due.insert(RunReason::FRAMING);
    }
    framed
}

/// Frames the children a seed holds its entry for; true if it held it.
fn frame_held(header: &Header, created: Option<Children>, epoch: &Arc<Epoch>, work: &mut AfterUnlock) -> bool {
    let Some(children) = created else {
        return false;
    };
    frame(header, &children, epoch, work);
    work.keep.extend(children);
    true
}
