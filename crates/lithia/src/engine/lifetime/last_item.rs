// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The last item of a disposed node, which each of its children still runs on: the last change before a disposal reaches
//! them all (spec §10.5).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use smallvec::SmallVec;

use crate::api::options::disposed;
use crate::engine::context;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::parts::Edge;
use crate::engine::graph::scheduling::{RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::constant;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support::{flags, rise};
use crate::engine::protocol::propagate;
use crate::engine::run::control::RunControl;
use crate::engine::sync::AtomicBool;

/// The last value of a node or output a disposal closes. Under `disposed: FAIL` it goes with the last child that keeps it.
pub(crate) struct LastItem {
    node: NodeRef,
    output: Option<u32>,
    /// Whether its disposal closed the node: that of one which came second is no item, and lets go of nothing.
    closed: AtomicBool,
}

impl LastItem {
    pub(crate) fn of(node: &NodeRef, output: Option<u32>) -> Arc<LastItem> {
        Arc::new(LastItem { node: node.clone(), output, closed: AtomicBool::new(false) })
    }

    /// Its disposal closes the node or output, whose locks the caller holds, before that shows it.
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Whether it is the last value of the node or output `id`.
    fn is_of(&self, id: NodeId) -> bool {
        self.closed.load(Ordering::SeqCst) && self.node.id_of(self.output) == id
    }
}

impl Drop for LastItem {
    fn drop(&mut self) {
        if !self.closed.load(Ordering::SeqCst) {
            return;
        }
        match self.output.and_then(|index: u32| self.node.outputs().get(index as usize)) {
            Some(output) if output.disposed() == disposed::FAIL => {
                output.release_value(self.node.identity().runtime());
            }
            None if self.node.identity().shape.ghost_fails() => self.node.release_own_value(),
            _ => {}
        }
    }
}

/// Last items, each with its stamp.
type LastItems = SmallVec<[(Arc<LastItem>, Stamp); 1]>;

/// What a node keeps for the parents it lost, disposed of or constant, until it comes to rest (spec §10.5).
#[derive(Default)]
pub(crate) struct LostParents {
    /// The last item of each parent disposed of that it has yet to run on or is running on, and that item's stamp.
    last_items: LastItems,
    /// How often it is kept for a change still to come: once for each last item but those a failure holds it back from, and
    /// once for each parent that came to rest above it.
    keeps: u32,
    /// Disposals of parents that a batch has yet to deliver to it.
    undelivered: u32,
}

impl LostParents {
    /// The last value of the node or output `id`, if it is among what it keeps.
    fn kept(&self, id: NodeId) -> Option<&(Arc<LastItem>, Stamp)> {
        self.last_items.iter().find(|(item, _): &&(Arc<LastItem>, Stamp)| item.is_of(id))
    }

    /// Takes `item` out, and what kept its node for it.
    fn take(&mut self, item: &Arc<LastItem>) -> LostParents {
        let Some(at) = self.last_items.iter().position(|(kept, _): &(Arc<LastItem>, Stamp)| Arc::ptr_eq(kept, item))
        else {
            return LostParents::default();
        };
        self.keeps -= 1;
        LostParents { last_items: smallvec::smallvec![self.last_items.swap_remove(at)], keeps: 1, undelivered: 0 }
    }

    /// Lets go of it all, which `node` kept, with no lock held.
    pub(crate) fn release(self, node: &NodeRef) {
        let _op: Operation = op::enter();
        rise::let_rest(node, self.keeps);
        drop(self.last_items);
    }
}

/// Whether the run or load whose code runs here is of a node that keeps the last value of the node or output `id` to run
/// on (spec §10.5).
pub(crate) fn is_kept_here(id: NodeId) -> bool {
    kept_here(|lost: &LostParents| lost.kept(id).is_some())
}

/// Has the node locked as `sched`, which the run here makes or refreshes, run on the last values of its disposed
/// `parents` that this run runs on: what a run makes is part of its result (spec §10.5).
pub(crate) fn take_along(sched: &mut SchedulingState, parents: &[NodeId]) {
    if parents.is_empty() {
        return;
    }
    let kept: LastItems = kept_here(|lost: &LostParents| {
        parents.iter().filter_map(|id: &NodeId| lost.kept(*id).cloned()).collect::<LastItems>()
    });
    if kept.is_empty() {
        return;
    }
    let runs: &mut RunSchedule = sched.body_run_state();
    // A refreshed node has yet to run on them again, and may keep them itself.
    runs.ran_at = Stamp::NONE;
    let lost: &mut LostParents = runs.lost_parents.get_or_insert_default();
    let is_new = |(item, _): &(Arc<LastItem>, Stamp)| -> bool {
        !lost.last_items.iter().any(|(kept, _): &(Arc<LastItem>, Stamp)| Arc::ptr_eq(kept, item))
    };
    let new: LastItems = kept.into_iter().filter(is_new).collect();
    lost.last_items.extend(new);
}

/// What `of` finds in what the node whose run or load runs here keeps, if one does.
fn kept_here<T: Default>(of: impl FnOnce(&LostParents) -> T) -> T {
    let running: Option<Arc<RunControl>> = context::creating_run();
    let Some(reader) = running.and_then(|run: Arc<RunControl>| run.node.upgrade()) else {
        return T::default();
    };
    let found: T = lost_parents(&reader.scheduling().lock()).map(of).unwrap_or_default();
    found
}

/// Has `reader`, if anything supports it, keep `item`, of a parent about to be disposed of, and lets nothing free it
/// before it ran on that; whether it does. Before the disposal, so that no read in between fails.
pub(crate) fn expect(reader: &NodeRef, item: &Arc<LastItem>) -> bool {
    if !is_supported(reader.as_node()) {
        return false;
    }
    rise::keep_until_rest(reader);
    let mut sched: SchedulingLockGuard<'_> = reader.scheduling().lock();
    let expects: bool = !reader.runs_no_more();
    if expects && let Some(runs) = sched.run_state_mut() {
        let lost: &mut LostParents = runs.lost_parents.get_or_insert_default();
        lost.last_items.push((item.clone(), Stamp::NONE));
        lost.keeps += 1;
        lost.undelivered += 1;
    }
    drop(sched);
    if !expects {
        rise::let_rest(reader, 1);
    }
    expects
}

/// Has `reader` let go of `item` again, whose parent another disposal closed first.
pub(crate) fn expect_no_more(reader: &NodeRef, item: &Arc<LastItem>) {
    let mut taken: LostParents = LostParents::default();
    if let Some(lost) = lost_parents_mut(&mut reader.scheduling().lock()) {
        taken = lost.take(item);
        lost.undelivered -= taken.keeps;
    }
    taken.release(reader);
    come_to_rest(reader);
}

/// `reader` lost a parent, whose last change `newest` its batch is about to deliver to it. Of `item`, if it expected that,
/// it keeps nothing where it ran on it and is at rest; one linked meanwhile was made after the disposal.
pub(crate) fn lost(reader: &NodeRef, item: Option<&Arc<LastItem>>, newest: Stamp) {
    let mut seen: LostParents = LostParents::default();
    {
        let mut sched: SchedulingLockGuard<'_> = reader.scheduling().lock();
        if reader.runs_no_more() {
            return;
        }
        let Some(item) = item else {
            if let Some(runs) = sched.run_state_mut() {
                runs.lost_parents.get_or_insert_default().undelivered += 1;
            }
            return;
        };
        let idle: bool = has_nothing_under_way(reader.as_node(), &sched)
            && !owes_itself(reader.as_node(), &sched, newest)
            && !is_held_back_from(reader, &sched, newest);
        if let Some(lost) = lost_parents_mut(&mut sched) {
            if idle {
                seen = lost.take(item);
            } else {
                let kept = lost
                    .last_items
                    .iter_mut()
                    .filter(|(kept, _): &&mut (Arc<LastItem>, Stamp)| Arc::ptr_eq(kept, item));
                kept.for_each(|(_, stamp): &mut (Arc<LastItem>, Stamp)| *stamp = newest);
            }
        }
    }
    if seen.keeps > 0 {
        hold_what_is_under_way_below(reader);
    }
    seen.release(reader);
}

/// A batch delivers the loss of a parent to `reader`.
pub(crate) fn delivered(reader: &NodeRef) {
    if let Some(lost) = lost_parents_mut(&mut reader.scheduling().lock()) {
        lost.undelivered = lost.undelivered.saturating_sub(1);
    }
}

/// `node`, which lost a parent, may have come to rest: what it kept for that goes, but for the last items a failure holds
/// it back from, its children keep themselves for the change it gave them, and it is a constant if nothing can change it
/// any more. With no lock held.
pub(crate) fn come_to_rest(node: &NodeRef) {
    let kept: LostParents = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        if lost_parents(&sched).is_none() || !is_at_rest(node.as_node(), &sched) {
            return;
        }
        let mut kept: LostParents = lost_parents_mut(&mut sched).map(std::mem::take).unwrap_or_default();
        let (held_back, seen): (LastItems, LastItems) = std::mem::take(&mut kept.last_items)
            .into_iter()
            .partition(|(_, stamp): &(Arc<LastItem>, Stamp)| is_held_back_from(node, &sched, *stamp));
        kept.last_items = seen;
        if let Some(lost) = lost_parents_mut(&mut sched) {
            lost.last_items = held_back;
        }
        kept
    };
    let _op: Operation = op::enter();
    if kept.keeps > 0 {
        hold_what_is_under_way_below(node);
    }
    kept.release(node);
    constant::settle_if_constant(node);
}

/// Keeps each node below `node` that a change is still under way to until it comes to rest: nothing but `node`, at rest
/// itself, may hold a chain there, through which its last change goes on (spec §10.5).
fn hold_what_is_under_way_below(node: &NodeRef) {
    let mut passed: BTreeSet<NodeId> = BTreeSet::new();
    let mut at_rest: Vec<NodeRef> = vec![node.clone()];
    while let Some(parent) = at_rest.pop() {
        for reader in parent.scheduling().subscribers() {
            // One held passes on what is below it as it comes to rest.
            if !hold_until_rest(&reader, &parent) && passed.insert(reader.identity().id) {
                at_rest.push(reader);
            }
        }
    }
}

/// Keeps `reader` until it comes to rest, if a change of its parent `from` is under way to it; whether it does.
fn hold_until_rest(reader: &NodeRef, from: &NodeRef) -> bool {
    if !is_supported(reader.as_node()) {
        return false;
    }
    rise::keep_until_rest(reader);
    let mut sched: SchedulingLockGuard<'_> = reader.scheduling().lock();
    let changing: bool = !reader.runs_no_more()
        && (!has_nothing_under_way(reader.as_node(), &sched)
            || owes_itself(reader.as_node(), &sched, newest_change_from(reader.as_node(), from)));
    if changing && let Some(runs) = sched.run_state_mut() {
        runs.lost_parents.get_or_insert_default().keeps += 1;
    }
    drop(sched);
    if !changing {
        rise::let_rest(reader, 1);
    }
    changing
}

/// The newest change of what `reader` reads of `parent`. Its disposal changed the state a disposed part shows, which is
/// none.
pub(crate) fn newest_change_from(reader: &dyn AnyNode, parent: &NodeRef) -> Stamp {
    let is_a_change = |edge: &Edge| edge.sub_node.is_a_value() || !parent.sub_node_is_disposed(edge.sub_node);
    newest_change_among(reader, parent, is_a_change)
}

/// The newest change of what `reader` reads of `parent` through the edges `counts` accepts.
pub(super) fn newest_change_among(reader: &dyn AnyNode, parent: &NodeRef, counts: impl Fn(&Edge) -> bool) -> Stamp {
    reader
        .edges()
        .iter()
        .filter(|edge: &&Edge| edge.parent == parent.identity().id && counts(edge))
        .map(|edge: &Edge| parent.sub_node_stamp(edge.sub_node))
        .max()
        .unwrap_or(Stamp::NONE)
}

/// Whether nothing is under way or due on `node`, locked as `sched`, and it has run on the last item of each parent it
/// lost, or failed with its parents instead.
pub(crate) fn is_at_rest(node: &dyn AnyNode, sched: &SchedulingState) -> bool {
    has_nothing_under_way(node, sched)
        && lost_parents(sched).is_none_or(|lost: &LostParents| {
            lost.undelivered == 0
                && !lost.last_items.iter().any(|(_, stamp): &(Arc<LastItem>, Stamp)| owes_itself(node, sched, *stamp))
        })
}

/// Whether no run of `node`, locked as `sched`, is under way, queued or owed, and no load.
fn has_nothing_under_way(node: &dyn AnyNode, sched: &SchedulingState) -> bool {
    sched.run_state().is_some_and(|runs: &RunSchedule| {
        runs.run_in_flight.is_none()
            && runs.handover.is_empty()
            && runs.entries.is_empty()
            && !runs.first_poll_is_due()
            && !runs.owes_a_run
    }) && !sched.queued
        && !sched.creation_undelivered
        && !node.every_visible_state().any(VisibleState::holds_a_load)
        && node.lifetime().loads_landing.load(Ordering::SeqCst) == 0
}

/// Whether the node locked as `sched` has yet to run on a change of the stamp `newest`; one its parents fail runs on none.
pub(crate) fn owes_itself(node: &dyn AnyNode, sched: &SchedulingState, newest: Stamp) -> bool {
    !node.visible_state().inherits_a_failure()
        && sched.run_state().is_some_and(|runs: &RunSchedule| newest > runs.ran_at)
}

/// Whether a failure of its parents that may still end keeps `node`, locked as `sched`, from the run it owes itself on a
/// change of the stamp `newest`: it runs on that as they recover (spec §9.2, §10.5).
fn is_held_back_from(node: &NodeRef, sched: &SchedulingState, newest: Stamp) -> bool {
    let owes = |runs: &RunSchedule| !propagate::last_run_stands(node.as_node(), runs) || newest > runs.ran_at;
    node.visible_state().inherits_a_failure() && sched.run_state().is_some_and(owes) && propagate::may_recover(node)
}

fn lost_parents(sched: &SchedulingState) -> Option<&LostParents> {
    sched.run_state().and_then(|runs: &RunSchedule| runs.lost_parents.as_deref())
}

fn lost_parents_mut(sched: &mut SchedulingState) -> Option<&mut LostParents> {
    sched.run_state_mut().and_then(|runs: &mut RunSchedule| runs.lost_parents.as_deref_mut())
}

fn is_supported(node: &dyn AnyNode) -> bool {
    node.lifetime().support_flags.load(Ordering::SeqCst) & flags::SUPPORTED != 0
}
