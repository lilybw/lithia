// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support edges beside parent ones: a child's and a creation's, a writer's to its targets, and the creation edges
//! a creator lets go of, taken back under its lock (spec §10.1, §10.2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::NodeHandle;
use crate::engine::graph::lifetime::{Lifetime, OutputLifetime, WritingNodes};
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::AnyOutput;

use crate::engine::graph::scheduling::{LetGo, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::RISING;
use crate::engine::lifetime::support::counts::{add, flags_of, settle_later};
use crate::engine::lifetime::support::flags::{
    BLOCKS, BY_CREATOR, DOWNSTREAM_OF_TARGET, DOWNSTREAM_OF_TARGET_DONE, LOST_CREATOR, SUPPORTED, UPSTREAM_OF_WRITER,
    UPSTREAM_OF_WRITER_DONE,
};
use crate::engine::lifetime::support::marks::spread;
use crate::engine::lifetime::support::rise::rise;
use crate::engine::sync::MutexGuard;

/// Counts a new child's edge from `parent`, or from its output at `output`, read under the parent's scheduling lock as
/// the child subscribes (spec §11.4 step 7), and passes on the parent's mark.
pub(crate) fn count_parent_edge(child: &Lifetime, parent: &dyn AnyNode, output: Option<u32>) {
    let (supporting, blocking): (i64, i64) = counted_through(parent, output);
    add(&child.support_edges, supporting);
    add(&child.blocking_parents, blocking);
    if flags_of(parent.lifetime()) & DOWNSTREAM_OF_TARGET != 0 {
        child.support_flags.fetch_or(DOWNSTREAM_OF_TARGET | DOWNSTREAM_OF_TARGET_DONE, Ordering::SeqCst);
    }
}

/// What an edge to the output of `parent` at `output`, or to `parent` itself, counts on its child as support and as
/// blocking: what `parent` does, and what the output does on its own (spec §10.2, §10.4).
fn counted_through(parent: &dyn AnyNode, output: Option<u32>) -> (i64, i64) {
    let flags: u32 = flags_of(parent.lifetime());
    let own: Option<&OutputLifetime> = output
        .and_then(|index: u32| parent.outputs().get(index as usize))
        .map(|output: &Arc<dyn AnyOutput>| output.lifetime());
    let supports: bool = own.is_some_and(|output: &OutputLifetime| output.supports.load(Ordering::SeqCst));
    let blocks: bool = own.is_some_and(|output: &OutputLifetime| output.blocks.load(Ordering::SeqCst));
    (i64::from(flags & SUPPORTED != 0) + i64::from(supports), i64::from(flags & BLOCKS != 0) + i64::from(blocks))
}

/// Counts a new node's creation edge from `creator`, read under the creator's scheduling lock as the
/// node joins its generation, and passes on the creator's mark.
pub(crate) fn count_creation_edge(node: &Lifetime, creator: &Lifetime) {
    let flags: u32 = flags_of(creator);
    if flags & SUPPORTED != 0 {
        node.support_flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
        add(&node.support_edges, 1);
    }
    if flags & DOWNSTREAM_OF_TARGET != 0 {
        node.support_flags.fetch_or(DOWNSTREAM_OF_TARGET | DOWNSTREAM_OF_TARGET_DONE, Ordering::SeqCst);
    }
}

/// The children `node`'s flags count on, once per edge; one to an output or a node disposed counts nothing (spec §10.4).
pub(super) fn counted_children(node: &dyn AnyNode, sched: &mut SchedulingState) -> impl Iterator<Item = NodeRef> {
    sched
        .readers(&SubNodesChanged::Every)
        .into_iter()
        .filter(|(_, sub_node): &(NodeRef, SubNode)| !node.sub_node_is_disposed(*sub_node))
        .map(|(child, _): (NodeRef, SubNode)| child)
}

/// Takes back what `count_parent_edge` counted on `reader` for one edge to `output` of `parent`, or to `parent` itself,
/// which is being disposed, under `parent`'s scheduling lock.
pub(crate) fn parent_edge_lost(reader: &Lifetime, parent: &dyn AnyNode, output: Option<u32>) {
    let (supporting, blocking): (i64, i64) = counted_through(parent, output);
    add(&reader.support_edges, -supporting);
    add(&reader.blocking_parents, -blocking);
    crate::engine::lifetime::op::count_falls(supporting as u64);
}

/// Counts `delta` more support edges into `target` from a node that may write it.
pub(super) fn count_writer_edge(target: &Lifetime, delta: i64) {
    if let Some(writers) = target.writing_nodes.lock().as_deref_mut() {
        writers.supporting += delta;
    }
    add(&target.support_edges, delta);
}

/// Takes back the writer's edges of a node that is being disposed, whose body writes no more, into `reached`; under its
/// scheduling lock (spec §10.4).
pub(crate) fn stop_writing(node: &dyn AnyNode, sched: &mut SchedulingState, reached: &mut Vec<NodeRef>) {
    let registered: bool = std::mem::take(&mut sched.registered);
    if !registered || flags_of(node.lifetime()) & SUPPORTED == 0 {
        return;
    }
    for target in node.write_targets().iter().filter_map(WeakNodeRef::upgrade) {
        count_writer_edge(target.lifetime(), -1);
        crate::engine::lifetime::op::count_falls(1);
        reached.push(target);
    }
}

/// Registers `node` as a writer of `targets`: the marks first, so a fall on the loop the new edges may
/// close sees them, then the edges, counted under the writer's own lock (spec §10.1, §11.4 step 1).
pub(crate) fn add_writer(node: &NodeRef, targets: &[NodeRef]) {
    let mut seen: Vec<NodeRef> = Vec::new();
    spread(node, UPSTREAM_OF_WRITER, UPSTREAM_OF_WRITER_DONE, &mut seen);
    for target in targets {
        spread(target, DOWNSTREAM_OF_TARGET, DOWNSTREAM_OF_TARGET_DONE, &mut seen);
    }
    drop(seen);
    let mut reached: Vec<NodeRef> = Vec::new();
    {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        sched.registered = true;
        let live: bool = flags_of(node.lifetime()) & SUPPORTED != 0;
        for target in targets {
            {
                let mut writers: MutexGuard<'_, Option<Box<WritingNodes>>> = target.lifetime().writing_nodes.lock();
                writers.get_or_insert_with(Box::default).nodes.push(Arc::downgrade(node));
            }
            if live {
                count_writer_edge(target.lifetime(), 1);
                reached.push(target.clone());
            }
        }
    }
    // The creation returns its handle once the targets, and what lags below them, are in line.
    if !reached.is_empty() {
        rise(&reached);
    }
}

/// Takes back a writer's edges as it is freed: its targets lose its support.
pub(crate) fn writer_freed(node: &dyn AnyNode, registered: bool) {
    if !registered || node.lifetime().support_flags.load(Ordering::SeqCst) & SUPPORTED == 0 {
        return;
    }
    for target in node.write_targets().iter().filter_map(WeakNodeRef::upgrade) {
        count_writer_edge(target.lifetime(), -1);
        crate::engine::lifetime::op::count_falls(1);
        settle_later(target, true);
    }
}

/// Marks what `handle` names scoped, for good: a node lives by its own handles from now on, and what depends on an
/// output stops once no outside handle holds that output (spec §10.2).
pub(crate) fn mark_scoped(handle: &NodeHandle) {
    match handle.output_index {
        None => mark_node_scoped(&handle.node),
        Some(index) => {
            handle.node.outputs()[index as usize].lifetime().scoped.store(true, Ordering::SeqCst);
            // Beside `crossed_zero`'s: a handle that comes or goes meanwhile sees the flag, or its count is seen below.
            crate::engine::sync::fence(Ordering::SeqCst);
            settle_output(&handle.node, index);
        }
    }
}

/// Brings in line what `host`'s output at `index` counts on its readers by its own, after its count of outside handles
/// crossed zero or it was scoped: they are up again before this returns, or settle with this thread's operation.
pub(crate) fn settle_output(host: &NodeRef, index: u32) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    let recounted: RecountedReaders = recount_output(host, &mut host.scheduling().lock(), index);
    recounted.settle();
}

/// The readers of an output whose own count of support or blocking changed on them, to settle once the lock is released.
#[derive(Default)]
#[must_use]
pub(crate) struct RecountedReaders {
    readers: Vec<NodeRef>,
    /// Whether they lost support or were blocked, rather than won it or were freed.
    lost: bool,
    /// Whether support fell.
    fell: bool,
}

impl RecountedReaders {
    /// Brings the readers in line with their counts, in this thread's operation.
    pub(crate) fn settle(self) {
        if !self.lost {
            rise(&self.readers);
            return;
        }
        if self.fell {
            crate::engine::lifetime::op::count_falls(self.readers.len() as u64);
        }
        for reader in self.readers {
            settle_later(reader, self.fell);
        }
    }
}

/// Recounts on its readers what `host`'s output at `index` counts by its own; under `host`'s scheduling lock, so that of
/// two threads the later leaves it as the counts say. Gives the readers to settle: all if it is held, else if that changed.
pub(crate) fn recount_output(host: &NodeRef, sched: &mut SchedulingState, index: u32) -> RecountedReaders {
    let output: &Arc<dyn AnyOutput> = &host.outputs()[index as usize];
    // A ghost supports and blocks nothing: its disposal took back what it counted.
    if output.visible_state().is_ghost() {
        return RecountedReaders::default();
    }
    let held: bool = output.lifetime().anchors.load(Ordering::SeqCst) & !RISING > 0;
    let supports: bool = held && host.visible_state().is_ghost();
    let blocks: bool = !held && output.lifetime().scoped.load(Ordering::SeqCst);
    let supported: bool = output.lifetime().supports.swap(supports, Ordering::SeqCst);
    let blocked: bool = output.lifetime().blocks.swap(blocks, Ordering::SeqCst);
    // A thread that let them go on may still be raising them: the handle that asks waits for that as well.
    if !held && (supports, blocks) == (supported, blocked) {
        return RecountedReaders::default();
    }
    let readers: Vec<NodeRef> = sched.readers_where(|sub_node: SubNode| host.output_of(sub_node) == Some(index));
    for reader in &readers {
        add(&reader.lifetime().support_edges, i64::from(supports) - i64::from(supported));
        add(&reader.lifetime().blocking_parents, i64::from(blocks) - i64::from(blocked));
    }
    RecountedReaders { readers, lost: !held, fell: supported && !supports }
}

/// Marks `node` scoped: support and its run's generation let go of it, and only its own
/// handles support it from now on (spec §10.2).
fn mark_node_scoped(node: &NodeRef) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    node.lifetime().scoped.store(true, Ordering::SeqCst);
    let creator: Option<NodeRef> = node.lifetime().hold_in(None).and_then(|weak: WeakNodeRef| weak.upgrade());
    let released: Option<NodeRef> = creator.as_ref().and_then(|creator: &NodeRef| {
        let mut sched: SchedulingLockGuard<'_> = creator.scheduling().lock();
        let removed: Option<NodeRef> = sched.remove_creation(node.identity().id);
        if removed.is_some() {
            creation_lost(node.lifetime());
        }
        drop(sched);
        removed
    });
    if released.is_some() {
        lost_creator(node.lifetime());
    }
    crate::engine::lifetime::op::defer_resume(node);
    settle_later(node.clone(), true);
    drop(released);
    drop(creator);
}

/// Takes back the creation edges of the nodes `let_go` names in `list`, under their creator's lock (H1 of `Lifetimes.tla`).
pub(crate) fn creations_lost(list: &[NodeRef], let_go: LetGo) {
    for node in let_go.of(list) {
        creation_lost(node.lifetime());
    }
}

/// Takes back the creation edge of a node its creator lets go of, under the creator's lock (H1 of `Lifetimes.tla`).
pub(crate) fn creation_lost(lifetime: &Lifetime) {
    if lifetime.support_flags.fetch_and(!BY_CREATOR, Ordering::SeqCst) & BY_CREATOR != 0 {
        add(&lifetime.support_edges, -1);
        lifetime.support_flags.fetch_or(LOST_CREATOR, Ordering::SeqCst);
    }
}

/// Whether a node its creator let go of lost a counted edge with it; true once, for the release to settle.
pub(super) fn lost_creator(lifetime: &Lifetime) -> bool {
    let lost: bool = lifetime.support_flags.fetch_and(!LOST_CREATOR, Ordering::SeqCst) & LOST_CREATOR != 0;
    // A release that took no edge back under the creator's lock takes it back here.
    let late: bool = lifetime.support_flags.fetch_and(!BY_CREATOR, Ordering::SeqCst) & BY_CREATOR != 0;
    if late {
        add(&lifetime.support_edges, -1);
    }
    if lost || late {
        crate::engine::lifetime::op::count_falls(1);
    }
    lost || late
}

/// Releases a run's generation: each member settles the creation edge it lost.
pub(crate) fn release_generation(members: Vec<NodeRef>) {
    if members.is_empty() {
        return;
    }
    let _op: Operation = crate::engine::lifetime::op::enter();
    for member in members {
        let _: Option<WeakNodeRef> = member.lifetime().hold_in(None);
        crate::engine::lifetime::op::defer_resume(&member);
        // A keyed one may be a constant now that nothing refreshes it.
        if member.keyed().is_some() {
            crate::engine::lifetime::last_item::come_to_rest(&member);
        }
        if lost_creator(member.lifetime()) {
            settle_later(member, true);
        }
    }
}
