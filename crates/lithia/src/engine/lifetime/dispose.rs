// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Manual disposal and ghosts (spec §10.4, §10.5).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::engine::context;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{ChangeSender, NodeRef, WeakNodeRef};
use crate::engine::graph::scheduling::{LetGo, SchedulingLockGuard};
use crate::engine::graph::visible_state::phase;
use crate::engine::lifetime::support;
use crate::engine::lifetime::teardown::detach;
use crate::engine::protocol;
use crate::engine::protocol::batch;
use crate::engine::sync::MutexGuard;

/// Frees `root` and every descendant with no live parent outside the freed branch.
#[track_caller]
pub(crate) fn dispose(root: &NodeRef) {
    context::assert_not_in_closure("lithia::dispose");
    dispose_unchecked(root);
}

/// `dispose`, also from inside a closure: for a new node whose parents are all ghosts.
pub(crate) fn dispose_unchecked(root: &NodeRef) {
    let shared_root: crate::engine::graph::node::SharedDomains<'_> = root.shared_domains();
    if shared_root.visible_state.is_ghost() {
        return;
    }
    let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();

    // Every descendant, in NodeId order, which is topological.
    let mut closure: BTreeMap<NodeId, NodeRef> = BTreeMap::new();
    let mut stack: Vec<NodeRef> = vec![root.clone()];
    while let Some(node) = stack.pop() {
        for child in node.scheduling().subscribers() {
            let id: NodeId = child.identity().id;
            if let std::collections::btree_map::Entry::Vacant(slot) = closure.entry(id) {
                slot.insert(child.clone());
                stack.push(child);
            }
        }
    }

    let mut freed: Vec<NodeRef> = vec![root.clone()];
    let mut freed_ids: BTreeSet<NodeId> = BTreeSet::from([shared_root.identity.id]);
    let mut survivors: Vec<NodeRef> = Vec::new();
    for (id, node) in &closure {
        if node.visible_state().is_ghost() {
            continue;
        }
        let all_freed: bool =
            node.parent_ids().all(|parent: NodeId| freed_ids.contains(&parent) || is_ghost_parent(node, parent));
        if all_freed {
            freed_ids.insert(*id);
            freed.push(node.clone());
        } else {
            survivors.push(node.clone());
        }
    }
    survivors.retain(|node: &NodeRef| !freed_ids.contains(&node.identity().id));

    for node in &freed {
        mark_ghost(node);
        // A ghost supports nothing: its children, targets and creations lose its edges (spec §10.4).
        crate::engine::lifetime::support::counts::settle_later(node.clone(), false);
    }
    // Children linked after the walk but before their parent closed are handled here, as the
    // walk would have; a child linked later finds the parent closed and handles itself.
    let mut late: Vec<NodeRef> = Vec::new();
    for node in &freed {
        for child in teardown(node) {
            let id: NodeId = child.identity().id;
            if !closure.contains_key(&id) && !late.iter().any(|known: &NodeRef| known.identity().id == id) {
                late.push(child);
            }
        }
    }
    let (orphans, late): (Vec<NodeRef>, Vec<NodeRef>) = late.into_iter().partition(|node: &NodeRef| {
        node.parent_ids().all(|parent: NodeId| freed_ids.contains(&parent) || is_ghost_parent(node, parent))
    });
    survivors.extend(late);
    let reruns: Vec<WeakNodeRef> = survivors
        .iter()
        .filter(|node: &&NodeRef| node.parent_ids().any(|parent: NodeId| freed_ids.contains(&parent)))
        .map(Arc::downgrade)
        .collect();
    drop(closure);
    drop(survivors);
    batch::record_reruns(reruns);
    drop(freed);
    for orphan in orphans {
        dispose_unchecked(&orphan);
    }
}

fn is_ghost_parent(node: &NodeRef, parent: NodeId) -> bool {
    let Some(parents) = node.lock_parents() else {
        return false;
    };
    parents
        .as_ref()
        .and_then(|list: &Vec<NodeRef>| list.iter().find(|p: &&NodeRef| p.identity().id == parent))
        .is_some_and(|p: &NodeRef| p.visible_state().is_ghost())
}

/// Enters `Ghost` under the write lock, so no write can land afterwards.
fn mark_ghost(node: &NodeRef) {
    let shared_node: crate::engine::graph::node::SharedDomains<'_> = node.shared_domains();
    let _write: MutexGuard<'_, ()> = shared_node.scheduling.write_lock.lock();
    shared_node.visible_state.transition(phase::GHOST, phase::PENDING);
}

/// Tears a ghost down; returns the children linked when it closed.
fn teardown(node: &NodeRef) -> Vec<NodeRef> {
    let shared_node: crate::engine::graph::node::SharedDomains<'_> = node.shared_domains();
    protocol::lifecycle::retire(node);
    // The children linked by the time it closes, under the lock `link` takes: a child linked later
    // finds the node closed.
    let mut generation: Vec<NodeRef> = Vec::new();
    let linked: Vec<NodeRef> = {
        let mut sched: SchedulingLockGuard<'_> = shared_node.scheduling.lock();
        let (let_go, linked): (LetGo, Vec<NodeRef>) = sched.close(&mut generation);
        support::edges::creations_lost(&generation, let_go);
        linked
    };
    let me: Option<NodeRef> = shared_node.lifetime.support.lock().take();
    if me.is_some() {
        crate::engine::diag::support_released(shared_node.identity.site);
    }
    let sender: Option<ChangeSender> = shared_node.visible_state.changes.lock().take();
    drop(sender);
    // Its state's and error's streams end too, after the ghost's state its retirement stabilized (spec §3.4).
    let sender: Option<ChangeSender> = shared_node.visible_state.stamps.watchers.lock().take();
    drop(sender);
    node.release_payload();
    detach(node.as_node()).release(generation);
    drop(me);
    linked
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::fixtures::{reader_with, source};

    #[test]
    fn a_ghost_parent_is_found_among_a_nodes_parents_by_its_id() {
        let input: crate::api::handle::SourceHandle<u32> = source();
        let other: crate::api::handle::SourceHandle<u32> = source();
        let (reader, _runtime): (crate::api::handle::DerivedHandle<u32>, tokio::runtime::Runtime) =
            reader_with(&input, crate::api::options::resilience::COMPLETE);
        let (parent, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        let stranger: NodeRef = other.node.erased();
        let (parent_id, stranger_id): (NodeId, NodeId) = (parent.identity().id, stranger.identity().id);
        assert!(!is_ghost_parent(&child, parent_id), "a live parent");
        assert!(!is_ghost_parent(&child, stranger_id), "no parent at all");
        stranger.visible_state().phase.fetch_or(phase::GHOST, std::sync::atomic::Ordering::SeqCst);
        assert!(!is_ghost_parent(&child, stranger_id), "a ghost that is no parent of it");
        parent.visible_state().phase.fetch_or(phase::GHOST, std::sync::atomic::Ordering::SeqCst);
        assert!(is_ghost_parent(&child, parent_id), "a ghost parent");
        assert!(!is_ghost_parent(&parent, parent_id), "a node with no parents");
    }
}
