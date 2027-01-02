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
use crate::engine::graph::parts::Edge;
use crate::engine::graph::scheduling::{SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{add, flags_of, settle_later};
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, HOLDS_ITS_PARENTS, SUPPORTED};
use crate::engine::sync::AtomicU64;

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

/// Counts `delta` on each of `parents`, and on the outputs it reads of them, for the edges of `node`, which a handle holds from
/// now on or no more; appends those this gives the first held reader or takes the last from (spec §10.2).
pub(crate) fn count_held_reader(node: &dyn AnyNode, parents: &[NodeRef], delta: i64, reached: &mut Vec<NodeRef>) {
    for parent in parents {
        let count_on = |held_readers: &AtomicU64| -> bool {
            let before: u64 = held_readers.fetch_add(delta as u64, Ordering::SeqCst);
            before == 0 || before.wrapping_add(delta as u64) == 0
        };
        let mut crossed: bool = false;
        for edge in node.edges().iter().filter(|edge: &&Edge| edge.parent == parent.identity().id) {
            crossed |= count_on(&parent.lifetime().held_readers);
            if let Some(index) = parent.output_of(edge.sub_node) {
                crossed |= count_on(&parent.outputs()[index as usize].lifetime().held_readers);
            }
        }
        if crossed {
            reached.push(parent.clone());
        }
    }
}

/// Takes the list of `node`'s parents, which count it among their held readers no more, and settles them.
pub(in crate::engine::lifetime) fn take_parents(node: &dyn AnyNode) -> Option<Parents> {
    let mut let_go_of: Vec<NodeRef> = Vec::new();
    let parents: Option<Parents> = {
        let _sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        let parents: Parents = node.lock_parents()?.take()?;
        if flags_of(node.lifetime()) & HOLDS_ITS_PARENTS != 0 {
            count_held_reader(node, &parents, -1, &mut let_go_of);
        }
        Some(parents)
    };
    let_go_of.into_iter().for_each(settle_later);
    parents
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

/// Brings what `host`'s output at `index` counts on its readers by its own in line, under `host`'s scheduling lock, appending
/// those it changed: held by a handle, it supports them once its host-node is disposed of; scoped and held by none, it is over
/// for good, which blocks them and ends its loads (spec §10.2, §10.4).
pub(crate) fn recount_output(
    host: &NodeRef,
    sched: &mut SchedulingState,
    index: usize,
    reached: &mut Vec<NodeRef>,
    dropped: &mut DroppedLoads,
) {
    let output: &Arc<dyn AnyOutput> = &host.outputs()[index];
    let lifetime: &OutputLifetime = output.lifetime();
    // A ghost supports and blocks nothing: its disposal took back what it counted.
    if output.visible_state().is_ghost() {
        return;
    }
    let has_a_handle: bool = lifetime.anchors.load(Ordering::SeqCst) > 0;
    let is_held: bool = has_a_handle || lifetime.held_readers.load(Ordering::SeqCst) > 0;
    let supports: bool = has_a_handle && host.visible_state().is_ghost();
    let supported: bool = lifetime.supports.swap(supports, Ordering::SeqCst);
    let blocked: bool = lifetime.blocks.load(Ordering::SeqCst);
    let blocks: bool = blocked || (!is_held && lifetime.scoped.load(Ordering::SeqCst));
    if (supports, blocks) == (supported, blocked) {
        return;
    }
    if blocks && !blocked {
        lifetime.blocks.store(true, Ordering::SeqCst);
        dropped.append(output.visible_state().drop_every_load());
    }
    for reader in sched.readers_where(|sub_node: SubNode| host.output_of(sub_node) == Some(index as u32)) {
        add(&reader.lifetime().support_edges, i64::from(supports) - i64::from(supported));
        add(&reader.lifetime().blocking_parents, i64::from(blocks) - i64::from(blocked));
        reached.push(reader);
    }
}

/// Marks `node` scoped: support and its run's generation let go of it (spec §10.2).
fn mark_node_scoped(node: &NodeRef) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    node.lifetime().scoped.store(true, Ordering::SeqCst);
    leave_maker(node);
    crate::engine::lifetime::op::defer_resume(node);
    settle_later(node.clone());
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
        crate::engine::lifetime::op::defer_resume(&member);
        // A keyed one may be a constant now that nothing refreshes it.
        if member.keyed().is_some() {
            crate::engine::lifetime::last_item::come_to_rest(&member);
        }
        creation_lost(member.lifetime());
        settle_later(member);
    }
}
