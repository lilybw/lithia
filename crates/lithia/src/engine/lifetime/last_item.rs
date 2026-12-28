// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The last item of a disposed node, which each of its children still runs on: the last change before a disposal reaches
//! them all (spec §10.5).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::api::options::disposed;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::parts::Edge;
use crate::engine::graph::scheduling::{RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::constant;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support::{self, flags};

/// The last value of a disposed node or output. Under `disposed: FAIL` it goes with the last child that keeps it.
pub(crate) struct LastItem {
    node: NodeRef,
    output: Option<u32>,
}

impl LastItem {
    pub(crate) fn of(node: &NodeRef, output: Option<u32>) -> Arc<LastItem> {
        Arc::new(LastItem { node: node.clone(), output })
    }

    /// Whether it is the last value of the node `node`, or of its output at `output`.
    fn is_of(&self, node: NodeId, output: Option<u32>) -> bool {
        self.node.identity().id == node && self.output == output
    }
}

impl Drop for LastItem {
    fn drop(&mut self) {
        match self.output.and_then(|index: u32| self.node.outputs().get(index as usize)) {
            Some(output) if output.disposed() == disposed::FAIL => {
                output.release_value(self.node.identity().runtime());
            }
            None if self.node.identity().shape.ghost_fails() => self.node.release_own_value(),
            _ => {}
        }
    }
}

/// What a node keeps for the parents it lost, disposed of or constant, until it comes to rest (spec §10.5).
#[derive(Default)]
pub(crate) struct LostParents {
    /// The last item of each parent disposed of that it has yet to run on or is running on, and that item's stamp.
    last_items: Vec<(Arc<LastItem>, Stamp)>,
    /// Anchors that keep it for a change still to come: one for each last item, and those a parent coming to rest handed on.
    anchors: usize,
    /// Disposals of parents that a batch has yet to deliver to it.
    undelivered: usize,
}

impl LostParents {
    /// Whether the last value of `node`, or of its output at `output`, is among what it keeps.
    fn keeps(&self, node: NodeId, output: Option<u32>) -> bool {
        self.last_items.iter().any(|(item, _): &(Arc<LastItem>, Stamp)| item.is_of(node, output))
    }

    /// Takes `item` out, and the anchor kept with it.
    fn take(&mut self, item: &Arc<LastItem>) -> LostParents {
        let Some(at) = self.last_items.iter().position(|(kept, _): &(Arc<LastItem>, Stamp)| Arc::ptr_eq(kept, item))
        else {
            return LostParents::default();
        };
        self.anchors -= 1;
        LostParents { last_items: vec![self.last_items.swap_remove(at)], anchors: 1, undelivered: 0 }
    }

    /// Lets go of it all, which `node` kept, with no lock held.
    pub(crate) fn release(self, node: &NodeRef) {
        let _op: Operation = op::enter();
        give_back_anchors(node, self.anchors);
        drop(self.last_items);
    }
}

/// Whether the run or load whose code runs here is of a node that keeps the last value of `node`, or of its output at
/// `output`, to run on (spec §10.5).
pub(crate) fn is_kept_here(node: NodeId, output: Option<u32>) -> bool {
    let Some(reader) = crate::engine::context::creating_run()
        .and_then(|run: Arc<crate::engine::run::control::RunControl>| run.node.upgrade())
    else {
        return false;
    };
    let kept: bool =
        lost_parents(&reader.scheduling().lock()).is_some_and(|lost: &LostParents| lost.keeps(node, output));
    kept
}

/// Has `reader`, if anything supports it, keep `item`, of a parent about to be disposed of, and lets nothing free it
/// before it ran on that; whether it does. Before the disposal, so that no read in between fails.
pub(crate) fn expect(reader: &NodeRef, item: &Arc<LastItem>) -> bool {
    if !is_supported(reader.as_node()) {
        return false;
    }
    support::rise::add_anchors(reader.lifetime(), 1, || reader.clone());
    let mut sched: SchedulingLockGuard<'_> = reader.scheduling().lock();
    let expects: bool = !reader.runs_no_more();
    if expects && let Some(runs) = sched.run_state_mut() {
        let lost: &mut LostParents = runs.lost_parents.get_or_insert_default();
        lost.last_items.push((item.clone(), Stamp::NONE));
        lost.anchors += 1;
        lost.undelivered += 1;
    }
    drop(sched);
    if !expects {
        give_back_anchors(reader, 1);
    }
    expects
}

/// Has `reader` let go of `item` again, whose parent another disposal closed first.
pub(crate) fn expect_no_more(reader: &NodeRef, item: &Arc<LastItem>) {
    let mut taken: LostParents = LostParents::default();
    if let Some(lost) = lost_parents_mut(&mut reader.scheduling().lock()) {
        taken = lost.take(item);
        lost.undelivered -= taken.anchors;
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
        let idle: bool = has_nothing_under_way(reader.as_node(), &sched) && !owes_itself(&sched, newest);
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
    if seen.anchors > 0 {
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

/// `node`, which lost a parent, may have come to rest: what it kept for that goes, its children keep themselves for the
/// change it gave them, and it is a constant if nothing can change it any more. With no lock held.
pub(crate) fn come_to_rest(node: &NodeRef) {
    let kept: LostParents = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        if lost_parents(&sched).is_none() || !is_at_rest(node.as_node(), &sched) {
            return;
        }
        lost_parents_mut(&mut sched).map(std::mem::take).unwrap_or_default()
    };
    let _op: Operation = op::enter();
    if kept.anchors > 0 {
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
    support::rise::add_anchors(reader.lifetime(), 1, || reader.clone());
    let mut sched: SchedulingLockGuard<'_> = reader.scheduling().lock();
    let changing: bool = !reader.runs_no_more()
        && (!has_nothing_under_way(reader.as_node(), &sched)
            || owes_itself(&sched, newest_change_from(reader.as_node(), from, |_: Option<u32>| true)));
    if changing && let Some(runs) = sched.run_state_mut() {
        runs.lost_parents.get_or_insert_default().anchors += 1;
    }
    drop(sched);
    if !changing {
        give_back_anchors(reader, 1);
    }
    changing
}

/// The newest change of the parts of `parent` that `reader` reads, among those `reads` accepts, by their output.
pub(crate) fn newest_change_from(reader: &dyn AnyNode, parent: &NodeRef, reads: impl Fn(Option<u32>) -> bool) -> Stamp {
    reader
        .edges()
        .iter()
        .filter(|edge: &&Edge| edge.parent == parent.identity().id && reads(parent.output_of(edge.sub_node)))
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
                && !lost.last_items.iter().any(|(_, stamp): &(Arc<LastItem>, Stamp)| owes_itself(sched, *stamp))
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
pub(crate) fn owes_itself(sched: &SchedulingState, newest: Stamp) -> bool {
    !sched.failed_by_parents && sched.run_state().is_some_and(|runs: &RunSchedule| newest > runs.ran_at)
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

/// Takes back `count` anchors of `node`, whose last may let go of it.
fn give_back_anchors(node: &NodeRef, count: usize) {
    if count == 0 {
        return;
    }
    let before: usize = node.lifetime().anchors.fetch_sub(count, Ordering::SeqCst) & !support::RISING;
    if before == count {
        support::counts::note_last_anchor_fell(node.clone());
    }
}
