// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Manual disposal and ghosts (spec §10.4, §10.5).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::engine::context;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{ChangeSender, NodeRef, Parents, WeakNodeRef};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::scheduling::{LetGo, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::visible_state::phase;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support;
use crate::engine::lifetime::support::edges::RecountedReaders;
use crate::engine::lifetime::teardown::detach;
use crate::engine::protocol;
use crate::engine::protocol::batch;
use crate::engine::sync::MutexGuard;

/// Disposes the node `host`, or its output at `output` alone, and frees every descendant with no live parent left.
#[track_caller]
pub(crate) fn dispose(host: &NodeRef, output: Option<u32>) {
    context::assert_not_in_closure("lithia::dispose");
    match output {
        None => dispose_unchecked(host),
        Some(index) => dispose_output(host, index),
    }
}

/// `dispose` of a node, also from inside a closure: for a new node whose parents are all ghosts.
pub(crate) fn dispose_unchecked(root: &NodeRef) {
    if root.visible_state().is_ghost() {
        return;
    }
    let _op: Operation = op::enter();
    free_below(Some(root), Vec::new());
}

/// Disposes one output of `host`, whose body goes on: what it emits there is dropped (spec §3.7, §10.4).
fn dispose_output(host: &NodeRef, index: u32) {
    let _op: Operation = op::enter();
    let output: &Arc<dyn AnyOutput> = &host.outputs()[index as usize];
    let readers: Vec<NodeRef> = {
        let _write: MutexGuard<'_, ()> = host.scheduling().write_lock.lock();
        let mut sched: SchedulingLockGuard<'_> = host.scheduling().lock();
        if output.visible_state().is_ghost() {
            return;
        }
        let readers: Vec<NodeRef> = close_part(host, &mut sched, Some(index));
        // With the lock still held: a child linked later finds the output closed, and what it shows as a ghost.
        let _: Stamp = output.visible_state().stabilize(output.disposed().0);
        readers
    };
    for reader in &readers {
        support::counts::settle_later(reader.clone(), true);
    }
    output.visible_state().drop_every_load().wake();
    // Its state's streams give the ghost's state before they end (spec §3.4).
    output.visible_state().stamps.wake();
    output.release(false, host.identity().runtime());
    free_below(None, readers);
}

/// Makes `host`'s output at `output`, or its own value, a ghost, which supports nothing, under its write and scheduling
/// locks: no write or emit lands in it afterwards. Its readers, once per edge, to settle once the locks are released.
fn close_part(host: &NodeRef, sched: &mut SchedulingState, output: Option<u32>) -> Vec<NodeRef> {
    // Before the counts change: a trial that read the edges and not yet the counts walks again.
    sched.lose_edges();
    let readers: Vec<NodeRef> = sched.readers_where(|sub_node: SubNode| host.output_of(sub_node) == output);
    for reader in &readers {
        support::edges::parent_edge_lost(reader.lifetime(), host.as_node(), output);
    }
    host.visible_state_of(output).transition(phase::GHOST, phase::PENDING);
    readers
}

/// Frees `root`, if any, and every node below it, or below `readers`, those of a disposed output, that depends on
/// nothing else that is live; the others that lost a parent rerun.
fn free_below(root: Option<&NodeRef>, readers: Vec<NodeRef>) {
    // Every descendant, in NodeId order, which is topological.
    let mut closure: BTreeMap<NodeId, NodeRef> = BTreeMap::new();
    let lost_an_output: BTreeSet<NodeId> = readers.iter().map(|reader: &NodeRef| reader.identity().id).collect();
    let mut found: Vec<NodeRef> = readers;
    if let Some(root) = root {
        found.extend(root.scheduling().subscribers());
    }
    while let Some(child) = found.pop() {
        if let std::collections::btree_map::Entry::Vacant(slot) = closure.entry(child.identity().id) {
            found.extend(child.scheduling().subscribers());
            slot.insert(child);
        }
    }

    let mut freed: Vec<NodeRef> = root.cloned().into_iter().collect();
    let mut freed_ids: BTreeSet<NodeId> = freed.iter().map(|node: &NodeRef| node.identity().id).collect();
    let mut survivors: Vec<NodeRef> = Vec::new();
    for (id, node) in &closure {
        if node.visible_state().is_ghost() {
            continue;
        }
        if has_no_live_parent(node, &freed_ids) {
            freed_ids.insert(*id);
            freed.push(node.clone());
        } else {
            survivors.push(node.clone());
        }
    }

    for node in &freed {
        mark_ghost(node);
        // A ghost supports nothing: its children, targets and creations lose its edges (spec §10.4).
        support::counts::settle_later(node.clone(), false);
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
    let (orphans, late): (Vec<NodeRef>, Vec<NodeRef>) =
        late.into_iter().partition(|node: &NodeRef| has_no_live_parent(node, &freed_ids));
    survivors.extend(late);
    let reruns: Vec<WeakNodeRef> = survivors
        .iter()
        .filter(|node: &&NodeRef| {
            lost_an_output.contains(&node.identity().id)
                || node.parent_ids().any(|parent: NodeId| freed_ids.contains(&parent))
        })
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

/// Whether every parent of `node` is in `freed`, or a ghost as far as the node depends on it.
fn has_no_live_parent(node: &NodeRef, freed: &BTreeSet<NodeId>) -> bool {
    node.lock_parents().is_some_and(|parents: MutexGuard<'_, Option<Parents>>| {
        parents.as_ref().is_some_and(|list: &Parents| {
            list.iter().all(|parent: &NodeRef| {
                freed.contains(&parent.identity().id) || !node.depends_on_a_live_part_of(parent)
            })
        })
    })
}

/// Enters `Ghost`, its outputs with it, under the write lock, so no write can land afterwards.
fn mark_ghost(node: &NodeRef) {
    let mut reached: Vec<NodeRef> = Vec::new();
    let mut recounted: Vec<RecountedReaders> = Vec::new();
    {
        let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        for (index, output) in (0u32..).zip(node.outputs()) {
            if !output.visible_state().is_ghost() {
                reached.append(&mut close_part(node, &mut sched, Some(index)));
            }
        }
        reached.append(&mut close_part(node, &mut sched, None));
        support::edges::stop_writing(node.as_node(), &mut sched, &mut reached);
        // Beside `crossed_zero`'s: a handle that comes or goes meanwhile sees the ghost, or its count is seen here. Before
        // the node's own flags fall, so a reader of an output that is held never goes without support.
        crate::engine::sync::fence(std::sync::atomic::Ordering::SeqCst);
        for index in 0..node.outputs().len() as u32 {
            recounted.push(support::edges::recount_output(node, &mut sched, index));
        }
    }
    for readers in recounted {
        readers.settle();
    }
    for node in reached {
        support::counts::settle_later(node, true);
    }
}

/// Tears a ghost down; returns the children linked when it closed.
fn teardown(node: &NodeRef) -> Vec<NodeRef> {
    protocol::lifecycle::retire(node);
    // The children linked by the time it closes, under the lock `link` takes: a child linked later
    // finds the node closed.
    let mut generation: Vec<NodeRef> = Vec::new();
    let linked: Vec<NodeRef> = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        let (let_go, linked): (LetGo, Vec<NodeRef>) = sched.close(&mut generation);
        support::edges::creations_lost(&generation, let_go);
        linked
    };
    let me: Option<NodeRef> = node.lifetime().support.lock().take();
    if me.is_some() {
        crate::engine::diag::support_released(node.identity().site);
    }
    let sender: Option<ChangeSender> = node.visible_state().changes.lock().take();
    drop(sender);
    // Its state's and error's streams end too, after the ghost's state its retirement stabilized (spec §3.4).
    let sender: Option<ChangeSender> = node.visible_state().stamps.watchers.lock().take();
    drop(sender);
    node.release_payload();
    node.drop_every_load().wake();
    detach(node.as_node()).release(generation);
    drop(me);
    linked
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::api::options::{Options, Policies};
    use crate::engine::fixtures::{SITE, reader_with, source};
    use crate::engine::lifetime::support::trial::Trial;
    use crate::expand::hosts::source_host;
    use crate::expand::options::DefaultComparator;
    use crate::expand::outputs::{OutputDecl, OutputIndex, output_decl};

    #[test]
    fn a_node_has_no_live_parent_once_each_is_a_ghost_or_being_freed() {
        let input: SourceHandle<u32> = source();
        let (reader, _runtime): (crate::api::handle::DerivedHandle<u32>, tokio::runtime::Runtime) =
            reader_with(&input, crate::api::options::resilience::COMPLETE);
        let (parent, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        let none: BTreeSet<NodeId> = BTreeSet::new();
        assert!(!has_no_live_parent(&child, &none), "a live parent");
        assert!(!has_no_live_parent(&child, &BTreeSet::from([child.identity().id])), "a freed node that is no parent");
        assert!(has_no_live_parent(&child, &BTreeSet::from([parent.identity().id])), "a parent being freed");
        assert!(!has_no_live_parent(&parent, &none), "a node that has no parents loses none");
        parent.visible_state().phase.fetch_or(phase::GHOST, std::sync::atomic::Ordering::SeqCst);
        assert!(has_no_live_parent(&child, &none), "a ghost parent");
    }
    #[test]
    fn disposing_an_output_tells_the_trial_that_claimed_its_host_node() {
        let out: OutputIndex<u32> = OutputIndex::new(0);
        let own: Options<u32> = Options::new(Policies::new());
        let output: OutputDecl = output_decl(&SITE, out, Some(0), own, |_: DefaultComparator<u32>| None);
        let host: SourceHandle<()> = source_host(&SITE, (), Options::new(Policies::new()), vec![output]);
        let erased: NodeRef = host.node.erased();
        let trial: Arc<Trial> = Trial::fresh();
        erased.scheduling().lock().claim = Some(trial.clone());
        dispose(&erased, Some(0));
        erased.scheduling().lock().claim = None;
        assert!(trial.is_dirty(), "the trial may have counted the edges of the output's readers");
    }
}
