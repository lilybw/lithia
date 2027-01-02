// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support edges beside parent ones: a child's and a creation's, a writer's to its targets, and the creation edges
//! a creator lets go of, taken back under its lock (spec §10.1, §10.2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::NodeHandle;
use crate::engine::graph::lifetime::{Lifetime, OutputLifetime};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, NodeRef, Parents, WeakNodeRef};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::scheduling::{SchedulingLockGuard, SchedulingState};
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{add, flags_of, settle_later};
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, SUPPORTED};
use crate::engine::lifetime::support::look::{self, Look};

/// Counts a new child's edge from `parent`, or from its output at `output`, read under the parent's scheduling lock as
/// the child subscribes (spec §11.4 step 7).
pub(crate) fn count_parent_edge(child: &Lifetime, parent: &dyn AnyNode, output: Option<u32>) {
    let (supporting, blocking): (i64, i64) = counted_through(parent, output);
    add(&child.support_edges, supporting);
    add(&child.blocking_parents, blocking);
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

/// Takes the list of `node`'s parents, which it holds through its handles no more, and settles those it may have.
pub(in crate::engine::lifetime) fn take_parents(node: &dyn AnyNode) -> Option<Parents> {
    let parents: Parents = node.lock_parents()?.take()?;
    if look::is_marked(node.lifetime()) {
        look::forget(node.lifetime());
        parents.iter().cloned().for_each(settle_later);
    }
    Some(parents)
}

/// Counts a new node's creation edge from `creator`, read under the creator's scheduling lock as the
/// node joins its generation.
pub(crate) fn count_creation_edge(node: &Lifetime, creator: &Lifetime) {
    if flags_of(creator) & SUPPORTED != 0 {
        node.support_flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
        add(&node.support_edges, 1);
    }
}

/// The children `node`'s flags count on, once per edge; one to an output or a node disposed counts nothing (spec §10.4).
pub(super) fn counted_children(node: &dyn AnyNode, sched: &mut SchedulingState) -> Vec<NodeRef> {
    sched.readers_where(|sub_node: SubNode| !node.sub_node_is_disposed(sub_node))
}

/// Takes back what `count_parent_edge` counted on `reader` for one edge to `output` of `parent`, or to `parent` itself,
/// which is being disposed, under `parent`'s scheduling lock.
pub(crate) fn parent_edge_lost(reader: &Lifetime, parent: &dyn AnyNode, output: Option<u32>) {
    let (supporting, blocking): (i64, i64) = counted_through(parent, output);
    add(&reader.support_edges, -supporting);
    add(&reader.blocking_parents, -blocking);
}

/// Counts `delta` more support edges into `target` from a node that may write it.
fn count_writer_edge(target: &Lifetime, delta: i64) {
    if let Some(writers) = target.writing_nodes.lock().as_deref_mut() {
        writers.supporting += delta;
    }
    add(&target.support_edges, delta);
}

/// Registers `node`, just made, as a writer of `targets`, which its edges count on (spec §10.1, §11.4 step 1).
pub(crate) fn add_writer(node: &NodeRef, targets: &[NodeRef]) {
    node.scheduling().lock().registered = true;
    for target in targets {
        target.lifetime().writing_nodes.lock().get_or_insert_with(Box::default).nodes.push(Arc::downgrade(node));
        count_writer_edge(target.lifetime(), 1);
        settle_later(target.clone());
    }
}

/// Takes back the writer's edges of `node`, whose body is gone for good, if it still has them; with no lock held (spec §10.4).
pub(crate) fn writes_no_more(node: &dyn AnyNode) {
    if !std::mem::take(&mut node.scheduling().lock().registered) {
        return;
    }
    for target in node.write_targets().iter().filter_map(WeakNodeRef::upgrade) {
        count_writer_edge(target.lifetime(), -1);
        settle_later(target);
    }
}

/// Marks what `handle` names scoped, for good: a node or an output lives by handles alone from now on, its own and those of
/// what reads it, and what depends on it ends with it (spec §10.2).
pub(crate) fn mark_scoped(handle: &NodeHandle) {
    match handle.output_index {
        None => mark_node_scoped(&handle.node),
        Some(index) => {
            handle.node.outputs()[index as usize].lifetime().scoped.store(true, Ordering::SeqCst);
            settle_later(handle.node.clone());
        }
    }
}

/// Ends `host`'s output at `index` for good if it is scoped and no handle holds it, its own or a reader's: it blocks its
/// readers, which it appends, and its loads end (spec §10.2, §10.4). With no lock held.
pub(super) fn end_output_if_over(host: &NodeRef, index: u32, reached: &mut Vec<NodeRef>, dropped: &mut DroppedLoads) {
    let output: &Arc<dyn AnyOutput> = &host.outputs()[index as usize];
    let lifetime: &OutputLifetime = output.lifetime();
    let has_a_handle: bool = lifetime.anchors.load(Ordering::SeqCst) > 0;
    if has_a_handle || !lifetime.scoped.load(Ordering::SeqCst) || lifetime.blocks.load(Ordering::SeqCst) {
        return;
    }
    let mut look: Look = Look::begin();
    if look.finds_a_handle(host, Some(index)) {
        return;
    }
    let mut sched: SchedulingLockGuard<'_> = host.scheduling().lock();
    // A ghost blocks nothing: its disposal took back what it counted.
    if output.visible_state().is_ghost() || lifetime.blocks.swap(true, Ordering::SeqCst) {
        return;
    }
    dropped.append(output.visible_state().drop_every_load());
    for reader in sched.readers_where(|sub_node: SubNode| host.output_of(sub_node) == Some(index)) {
        add(&reader.lifetime().blocking_parents, 1);
        reached.push(reader);
    }
}

/// Brings what `host`'s output at `index` counts on its readers as support of its own in line, under `host`'s scheduling lock,
/// appending those it changed: held by a handle, it supports them once its host-node is disposed of (spec §10.4).
pub(super) fn recount_output(host: &NodeRef, sched: &mut SchedulingState, index: u32, reached: &mut Vec<NodeRef>) {
    let output: &Arc<dyn AnyOutput> = &host.outputs()[index as usize];
    // A ghost supports nothing: its disposal took back what it counted.
    if output.visible_state().is_ghost() {
        return;
    }
    let lifetime: &OutputLifetime = output.lifetime();
    let supports: bool = lifetime.anchors.load(Ordering::SeqCst) > 0 && host.visible_state().is_ghost();
    if lifetime.supports.swap(supports, Ordering::SeqCst) == supports {
        return;
    }
    for reader in sched.readers_where(|sub_node: SubNode| host.output_of(sub_node) == Some(index)) {
        add(&reader.lifetime().support_edges, if supports { 1 } else { -1 });
        reached.push(reader);
    }
}

/// Marks `node` scoped: support and its run's generation let go of it (spec §10.2).
fn mark_node_scoped(node: &NodeRef) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    node.lifetime().scoped.store(true, Ordering::SeqCst);
    leave_maker(node);
    settle_later(node.clone());
    crate::engine::lifetime::op::defer_resume(node);
}

/// Has `node`'s maker, if one holds it, let go of it. The caller settles the node.
pub(in crate::engine::lifetime) fn leave_maker(node: &NodeRef) {
    let creator: Option<NodeRef> = node.lifetime().hold_in(None).and_then(|weak: WeakNodeRef| weak.upgrade());
    let _released: Option<NodeRef> = creator.as_ref().and_then(|creator: &NodeRef| {
        let mut sched: SchedulingLockGuard<'_> = creator.scheduling().lock();
        sched.remove_creation(node.identity().id)
    });
    creation_lost(node.lifetime());
}

/// Lets support hold `node`, whose maker is gone: it is a node like any other (spec §10.1).
pub(crate) fn leave_behind(node: &NodeRef) {
    node.lifetime().supportable.store(true, Ordering::SeqCst);
}

/// Takes back the creation edge of a node its creator holds no more, so that no crossing of the creator's counts on it;
/// false if it counted none.
pub(super) fn creation_lost(lifetime: &Lifetime) -> bool {
    let counted: bool = lifetime.support_flags.fetch_and(!BY_CREATOR, Ordering::SeqCst) & BY_CREATOR != 0;
    if counted {
        add(&lifetime.support_edges, -1);
    }
    counted
}

/// Releases a run's generation: each member settles what holds it now, a maker that is gone having left it behind.
pub(crate) fn release_generation(members: Vec<NodeRef>) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    for member in members {
        let _: Option<WeakNodeRef> = member.lifetime().hold_in(None);
        // A keyed one may be a constant now that nothing refreshes it.
        if member.keyed().is_some() {
            crate::engine::lifetime::last_item::come_to_rest(&member);
        }
        creation_lost(member.lifetime());
        settle_later(member.clone());
        crate::engine::lifetime::op::defer_resume(&member);
    }
}
