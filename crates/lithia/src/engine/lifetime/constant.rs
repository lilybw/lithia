// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node that can change no more: each of its parents was disposed of or can't change either. It is a constant, which
//! keeps its value and lets go of what a run would need (spec §10.5).

use std::sync::atomic::Ordering;

use crate::engine::graph::node::{AnyNode, ChangeSender, NodeRef, Parents};
use crate::engine::graph::parts::{Edge, InputEdges, KeyAndCapturedInputs};
use crate::engine::graph::scheduling::{CreatorState, RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::lifetime::last_item::{self, LostParents};
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::{drops, ending, support};

impl dyn AnyNode {
    /// Whether the node can change no more, its outputs aside (spec §10.5).
    #[inline]
    pub(crate) fn is_constant(&self) -> bool {
        self.lifetime().constant.load(Ordering::SeqCst)
    }

    /// Whether its body never runs again: it was disposed of, or is a constant, or will be once its last emission, which is
    /// out, is delivered.
    #[inline]
    pub(crate) fn runs_no_more(&self) -> bool {
        self.visible_state().is_ghost() || self.is_constant() || ending::last_emission_is_out(self.lifetime())
    }
}

/// Makes `node` a constant if it is at rest and nothing can change it any more, and then the children it leaves so.
pub(super) fn settle_if_constant(node: &NodeRef) {
    if !every_parent_changes_no_more(node) || may_be_refreshed(node.as_node()) {
        return;
    }
    let kept: Option<Box<LostParents>> = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        if node.runs_no_more() || sched.is_at_work(node.as_node()) {
            return;
        }
        make_constant(node.as_node(), &mut sched)
    };
    let_go_of_what_a_run_needs(node, kept);
}

/// Makes `node`, locked as `sched`, a constant; what it kept for the parents it lost, for `let_go_of_what_a_run_needs`.
pub(super) fn make_constant(node: &dyn AnyNode, sched: &mut SchedulingState) -> Option<Box<LostParents>> {
    node.lifetime().constant.store(true, Ordering::SeqCst);
    sched.run_state_mut().and_then(|runs: &mut RunSchedule| runs.lost_parents.take())
}

/// Has `node`, just made a constant, let go of what a run would need and of what it `kept`, and looks at the children that
/// leaves unable to change. With no lock held.
pub(super) fn let_go_of_what_a_run_needs(node: &NodeRef, kept: Option<Box<LostParents>>) {
    let _op: Operation = op::enter();
    drop(kept);
    node.release_code();
    if let Some(captured) = node.keyed().and_then(|keyed: &KeyAndCapturedInputs| keyed.captured.lock().take()) {
        captured.release(node.identity().runtime());
    }
    // The streams of its value end once they gave the last one; its state and error can still be watched.
    let sender: Option<ChangeSender> = node.visible_state().changes.lock().take();
    drop(sender);
    let_go_of_parents(node);
    let (readers, keyed): (Vec<NodeRef>, Vec<NodeRef>) = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        let readers: Vec<NodeRef> =
            sched.readers_where(|sub_node: crate::access::sub_nodes::SubNode| node.output_of(sub_node).is_none());
        let keyed = |creations: &CreatorState| creations.keyed_nodes.iter().cloned().collect::<Vec<NodeRef>>();
        (readers, sched.creations.as_deref().map(keyed).unwrap_or_default())
    };
    // It refreshes the keyed nodes it made no more.
    keyed.iter().for_each(last_item::come_to_rest);
    for reader in readers {
        if let Some(runs) = reader.scheduling().lock().run_state_mut() {
            runs.lost_parents.get_or_insert_default();
        }
        last_item::come_to_rest(&reader);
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
    !parents.is_empty() && parents.iter().all(changes_no_more)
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
    let parents: Option<Parents> = node.inputs().and_then(|inputs: &InputEdges| inputs.parents.lock().take());
    let Some(list) = parents else {
        return;
    };
    for parent in &list {
        let left_unread: bool = {
            let mut guard: SchedulingLockGuard<'_> = parent.scheduling().lock();
            let sched: &mut SchedulingState = &mut guard;
            for edge in node.edges().iter().filter(|edge: &&Edge| edge.parent == parent.identity().id) {
                if !parent.sub_node_is_disposed(edge.sub_node) {
                    support::edges::parent_edge_lost(
                        node.lifetime(),
                        parent.as_node(),
                        parent.output_of(edge.sub_node),
                    );
                }
            }
            sched.subscribers.remove(node.identity().id) && sched.subscribers.is_empty()
        };
        // The last reader leaving may leave a memo unread (spec §12).
        if left_unread {
            support::counts::check_unread(&**parent);
        }
    }
    support::counts::settle_later(node.clone());
    drops::release_parents(list);
}
