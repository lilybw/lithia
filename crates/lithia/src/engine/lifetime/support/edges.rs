// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support edges beside parent ones: a child's and a creation's, a writer's to its targets, and the creation edges
//! a creator lets go of, taken back under its lock (spec §10.1, §10.2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::NodeHandle;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::AnyOutput;

use crate::engine::graph::scheduling::{LetGo, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{add, flags_of, settle_later};
use crate::engine::lifetime::support::flags::{
    BLOCKS, BY_CREATOR, DOWNSTREAM_OF_TARGET, DOWNSTREAM_OF_TARGET_DONE, LOST_CREATOR, SUPPORTED, UPSTREAM_OF_WRITER,
    UPSTREAM_OF_WRITER_DONE,
};
use crate::engine::lifetime::support::marks::spread;
use crate::engine::lifetime::support::rise::rise;

/// Counts a new child's edge from `parent`, or from its output at `output`, read under the parent's scheduling lock as
/// the child subscribes (spec §11.4 step 7), and passes on the parent's mark.
pub(crate) fn count_parent_edge(child: &Lifetime, parent: &dyn AnyNode, output: Option<u32>) {
    let flags: u32 = flags_of(parent.lifetime());
    if flags & SUPPORTED != 0 {
        add(&child.support_edges, 1);
    }
    if flags & BLOCKS != 0 {
        add(&child.blocking_parents, 1);
    }
    if output_blocks(parent, output) {
        add(&child.blocking_parents, 1);
    }
    if flags & DOWNSTREAM_OF_TARGET != 0 {
        child.support_flags.fetch_or(DOWNSTREAM_OF_TARGET | DOWNSTREAM_OF_TARGET_DONE, Ordering::SeqCst);
    }
}

/// Whether the output of `host` at `output`, if any, blocks its readers on its own (spec §10.2); a layer's sub-nodes
/// are no outputs.
fn output_blocks(host: &dyn AnyNode, output: Option<u32>) -> bool {
    output
        .and_then(|index: u32| host.outputs().get(index as usize))
        .is_some_and(|output: &Arc<dyn AnyOutput>| output.lifetime().blocks.load(Ordering::SeqCst))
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

/// The children `node`'s flags count on, once per edge; an edge to a disposed output counts nothing (spec §10.4).
pub(super) fn counted_children(node: &dyn AnyNode, sched: &mut SchedulingState) -> impl Iterator<Item = NodeRef> {
    sched
        .readers(&SubNodesChanged::Every)
        .into_iter()
        .filter(|(_, sub_node): &(NodeRef, SubNode)| !node.is_of_a_disposed_output(*sub_node))
        .map(|(child, _): (NodeRef, SubNode)| child)
}

/// Takes back what `node` counts on `reader` for one edge of its to the output at `output`, which is being disposed,
/// under `node`'s scheduling lock.
pub(crate) fn output_edge_lost(node: &dyn AnyNode, output: u32, reader: &Lifetime) {
    let flags: u32 = flags_of(node.lifetime());
    if flags & SUPPORTED != 0 {
        add(&reader.support_edges, -1);
        crate::engine::lifetime::op::count_falls(1);
    }
    if flags & BLOCKS != 0 {
        add(&reader.blocking_parents, -1);
    }
    if output_blocks(node, Some(output)) {
        add(&reader.blocking_parents, -1);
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
            target.lifetime().writing_nodes.lock().get_or_insert_with(Box::default).push(Arc::downgrade(node));
            if live {
                add(&target.lifetime().support_edges, 1);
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
        add(&target.lifetime().support_edges, -1);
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
            settle_scoped_output(handle);
        }
    }
}

/// Brings in line whether the scoped output `handle` names blocks its readers, after its count of outside handles
/// crossed zero or it was scoped: they are up again before this returns, or settle with this thread's operation.
pub(crate) fn settle_scoped_output(handle: &NodeHandle) {
    let Some(index) = handle.output_index else { return };
    let output: &Arc<dyn AnyOutput> = &handle.node.outputs()[index as usize];
    let _op: Operation = crate::engine::lifetime::op::enter();
    let mut sched: SchedulingLockGuard<'_> = handle.node.scheduling().lock();
    // Read under the lock, so of two threads that each cross zero the later leaves it as both counts say.
    let blocks: bool = output.lifetime().anchors.load(Ordering::SeqCst) == 0;
    // A ghost supports and blocks nothing: its disposal took back what it counted.
    if output.visible_state().is_ghost() || output.lifetime().blocks.swap(blocks, Ordering::SeqCst) == blocks {
        return;
    }
    let readers: Vec<NodeRef> = sched.readers_of_output(index);
    for reader in &readers {
        add(&reader.lifetime().blocking_parents, if blocks { 1 } else { -1 });
    }
    drop(sched);
    if blocks {
        for reader in readers {
            settle_later(reader, false);
        }
    } else {
        rise(&readers);
    }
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
        if lost_creator(member.lifetime()) {
            settle_later(member, true);
        }
    }
}
