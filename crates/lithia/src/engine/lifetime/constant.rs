// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node that can change no more: each of its parents was disposed of or can't change either. It is a constant, which
//! keeps its value and lets go of what a run would need (spec §10.5).

use std::sync::atomic::Ordering;

use crate::engine::graph::node::{AnyNode, ChangeSender, NodeRef};
use crate::engine::graph::parts::Edge;
use crate::engine::graph::scheduling::{CreatorState, RunSchedule, SchedulingLockGuard};
use crate::engine::lifetime::last_item::{self, LostParents};
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::{drops, ending, support};

impl dyn AnyNode {
    /// Whether the node can change no more, its outputs aside (spec §10.5).
    #[inline]
    pub(crate) fn is_constant(&self) -> bool {
        self.lifetime().constant.load(Ordering::SeqCst)
    }

    /// Whether its body never runs again: it was disposed of, or is a constant, or has ended, or will once its last emission,
    /// which is out, is delivered.
    #[inline]
    pub(crate) fn runs_no_more(&self) -> bool {
        support::counts::has_ended(self.lifetime()) || self.is_or_will_be_a_constant()
    }

    /// Whether it is a constant or was disposed of, or will be a constant once its last emission, which is out, is delivered.
    fn is_or_will_be_a_constant(&self) -> bool {
        self.visible_state().is_ghost() || self.is_constant() || ending::last_emission_is_out(self.lifetime())
    }
}

/// Makes `node` a constant if it is at rest and nothing can change it any more, appending the nodes that may leave so.
pub(super) fn settle_if_constant(node: &NodeRef, reached: &mut Vec<NodeRef>) {
    if !every_parent_changes_no_more(node) || may_be_refreshed(node.as_node()) {
        return;
    }
    {
        let sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        // One that has ended at rest may become a constant still, and its children with it.
        if node.is_or_will_be_a_constant() || sched.is_at_work(node.as_node()) {
            return;
        }
        node.lifetime().constant.store(true, Ordering::SeqCst);
    }
    let_go_of_what_a_run_needs(node, reached);
}

/// Has `node`, just made a constant, let go of what a run would need and of what it kept for the parents it lost, appending
/// the children and keyed nodes that may leave unable to change. With no lock held.
pub(super) fn let_go_of_what_a_run_needs(node: &NodeRef, reached: &mut Vec<NodeRef>) {
    let _op: Operation = op::enter();
    let lost_parents = |runs: &mut RunSchedule| runs.lost_parents.take();
    let kept: Option<Box<LostParents>> = node.scheduling().lock().run_state_mut().and_then(lost_parents);
    drop(kept);
    node.release_code();
    if let Some(keyed) = node.keyed() {
        keyed.let_go_of_kept(node.identity().runtime());
    }
    // The streams of its value end once they gave the last one; its state and error can still be watched.
    let sender: Option<ChangeSender> = node.visible_state().changes.lock().take();
    drop(sender);
    let_go_of_parents(node);
    let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
    let readers: Vec<NodeRef> =
        sched.readers_where(|sub_node: crate::access::sub_nodes::SubNode| node.output_of(sub_node).is_none());
    // It refreshes the keyed nodes it made no more.
    let keyed = |creations: &CreatorState| creations.keyed_nodes.iter().cloned().collect::<Vec<NodeRef>>();
    reached.extend(sched.creations.as_deref().map(keyed).unwrap_or_default());
    drop(sched);
    for reader in readers {
        if let Some(runs) = reader.scheduling().lock().run_state_mut() {
            runs.lost_parents.get_or_insert_default();
        }
        reached.push(reader);
    }
}

/// Whether each part it reads of its parents was disposed of, or is the value of a constant whose last change it ran on;
/// a node without parents is written instead. Once it is so, it stays so.
fn every_parent_changes_no_more(node: &NodeRef) -> bool {
    let parents: Vec<NodeRef> = {
        let Some(parents) = node.lock_parents() else {
            return false;
        };
        let Some(list) = parents.as_ref() else {
            return false;
        };
        list.to_vec()
    };
    let changes_no_more = |parent: &NodeRef| {
        node.edges()
            .iter()
            .filter(|edge: &&Edge| edge.parent == parent.identity().id)
            .all(|edge: &Edge| changes_no_more(parent, edge.sub_node.output()))
            && !last_item::owes_itself(
                node.as_node(),
                &node.scheduling().lock(),
                last_item::newest_change_from(node.as_node(), parent),
            )
    };
    parents.iter().all(changes_no_more)
}

/// Whether `node`, or its output at `output`, changes no more: an output of a constant can still be written.
pub(crate) fn changes_no_more(node: &NodeRef, output: Option<u32>) -> bool {
    let is_an_output: bool = output.is_some_and(|index: u32| (index as usize) < node.outputs().len());
    node.visible_state_of(output).is_ghost() || (node.is_constant() && !is_an_output)
}

/// Whether its creator may still refresh it with new captures: a keyed node held by one that can run again (spec §10.1,
/// Keyed nodes).
fn may_be_refreshed(node: &dyn AnyNode) -> bool {
    node.keyed().is_some() && node.lifetime().holder().is_some_and(|creator: NodeRef| !creator.is_constant())
}

/// Has a constant's parents forget it, which supports it no more.
fn let_go_of_parents(node: &NodeRef) {
    let Some(list) = support::edges::take_parents(node.as_node()) else {
        return;
    };
    for parent in &list {
        let mut sched: SchedulingLockGuard<'_> = parent.scheduling().lock();
        for edge in node.edges().iter().filter(|edge: &&Edge| edge.parent == parent.identity().id) {
            if !parent.sub_node_is_disposed(edge.sub_node) {
                support::edges::parent_edge_lost(node.lifetime(), parent.as_node(), parent.output_of(edge.sub_node));
            }
        }
        sched.subscribers.remove(node.identity().id);
    }
    support::counts::settle_later(node.clone());
    drops::release_parents(list);
}
