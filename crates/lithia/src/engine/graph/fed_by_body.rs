// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node's body feeds: the node's own value and its outputs, each with a state, an error and a load of its own.
//! What happens to the body is the node's alone, and reaches an output only as its `resilience` says (spec §3.7 rule 5).

use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::parts::Edge;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::{Failure, Site};

/// What became of a node's outputs as they followed its state.
#[derive(Default)]
#[must_use = "a dropped load ends once its task is woken"]
pub(crate) struct OutputsFollowed {
    /// The loads they let go of.
    pub(crate) dropped: DroppedLoads,
    /// Whether one failed that its host-node's recovery does not bring back.
    lost: bool,
}

impl dyn AnyNode {
    /// What the output at `output` shows, or the node itself.
    #[inline]
    pub(crate) fn visible_state_of(&self, output: Option<u32>) -> &VisibleState {
        output
            .and_then(|index: u32| self.outputs().get(index as usize))
            .map_or(self.visible_state(), |cell: &Arc<dyn AnyOutput>| cell.visible_state())
    }

    /// The output `sub_node` is of; none for a sub-node of the node itself, a layer's among them.
    pub(crate) fn output_of(&self, sub_node: SubNode) -> Option<u32> {
        sub_node.output().filter(|index: &u32| (*index as usize) < self.outputs().len())
    }

    /// Whether what `sub_node` belongs to was disposed, the output it is of, or the node: no edge to it supports or
    /// frees a child (spec §10.4).
    pub(crate) fn sub_node_is_disposed(&self, sub_node: SubNode) -> bool {
        self.visible_state_of(sub_node.output()).is_ghost()
    }

    /// Whether the node depends on something of its parent `parent` that is not disposed (spec §10.4).
    pub(crate) fn depends_on_a_live_part_of(&self, parent: &NodeRef) -> bool {
        self.edges()
            .iter()
            .any(|edge: &Edge| edge.parent == parent.identity().id && !parent.sub_node_is_disposed(edge.sub_node))
    }

    /// The identity of the output at `output`, or the node's (spec §5.1).
    pub(crate) fn id_of(&self, output: Option<u32>) -> NodeId {
        output
            .and_then(|index: u32| self.outputs().get(index as usize))
            .map_or(self.identity().id, |cell: &Arc<dyn AnyOutput>| cell.id())
    }

    /// The site of the output at `output`, or the node's (spec §4.3).
    pub(crate) fn site_of(&self, output: Option<u32>) -> &'static Site {
        output
            .and_then(|index: u32| self.outputs().get(index as usize))
            .map_or(self.identity().site, |cell: &Arc<dyn AnyOutput>| cell.site())
    }

    /// What the node shows, then what each of its outputs does.
    #[inline]
    pub(crate) fn every_visible_state(&self) -> impl Iterator<Item = &VisibleState> {
        let outputs: &[Arc<dyn AnyOutput>] = self.outputs();
        std::iter::once(self.visible_state())
            .chain(outputs.iter().map(|cell: &Arc<dyn AnyOutput>| cell.visible_state()))
    }

    /// A run of the body starts: the node is `Pending` until the body gives it a value or ends, and fails no more (spec
    /// §3.4, §8).
    #[inline]
    pub(crate) fn body_begins(&self) {
        self.visible_state().body_begins();
        // None fails, so nothing is dropped.
        let _: OutputsFollowed = self.outputs_follow_the_host();
    }

    /// The body panicked, or its runtime shut down: the node fails, and what a run handed over for its own value goes (spec
    /// §9.1).
    pub(crate) fn body_failed(&self, failure: Failure, dropped: &mut DroppedLoads) {
        dropped.append(self.visible_state().last_run_fails());
        self.visible_state().fail(failure);
        dropped.append(self.outputs_follow_the_host().dropped);
    }

    /// The node's parents fail it, and what a run handed over for its own value goes; whether it and the outputs that fail
    /// with it have what its last run gave them: none awaited anything, and none had failed by itself (spec §9.2).
    pub(crate) fn parents_failed(&self, failure: &Arc<Failure>, dropped: &mut DroppedLoads) -> bool {
        // First, so that no load fails it after the look at whether it has.
        let of_the_body: DroppedLoads = self.visible_state().last_run_fails();
        let given: bool = of_the_body.is_empty() && !self.visible_state().has_failed();
        dropped.append(of_the_body);
        self.visible_state().fail(failure.clone());
        let followed: OutputsFollowed = self.outputs_follow_the_host();
        dropped.append(followed.dropped);
        given && !followed.lost
    }

    /// The node's parents fail it no more, and what its last run gave still matches its inputs: it is restored as it
    /// was (spec §9.2).
    pub(crate) fn parents_recovered(&self) {
        if self.visible_state().has_failed() {
            self.visible_state().succeed(phase::FAILED);
        }
        let _: OutputsFollowed = self.outputs_follow_the_host();
    }

    /// The node's own state has changed: the outputs whose `resilience` says so fail as it has, or recover as it did
    /// (spec §9.2).
    #[inline]
    pub(crate) fn outputs_follow_the_host(&self) -> OutputsFollowed {
        let mut followed: OutputsFollowed = OutputsFollowed::default();
        // A disposed host-node's go on without it.
        if self.outputs().is_empty() || self.visible_state().is_ghost() {
            return followed;
        }
        loop {
            let failure: Option<Arc<Failure>> = self.failure();
            for visible in self.outputs_failing_with_the_host() {
                let Some(failure) = &failure else {
                    visible.recover_with_the_host();
                    continue;
                };
                let (dropped, lost): (DroppedLoads, bool) = visible.fail_with_the_host(failure);
                followed.dropped.append(dropped);
                followed.lost |= lost;
            }
            // A load that lands and parents that fail share no lock: the last to change the state is followed, so an output
            // has the error its host-node ends with.
            if self.failure().as_ref().map(Arc::as_ptr) == failure.as_ref().map(Arc::as_ptr) {
                return followed;
            }
        }
    }

    /// The node is disposed of: the outputs whose `resilience` says so fail as `failure`, or, without one, go on as they were
    /// before the node failed them last (spec §10.5).
    pub(crate) fn outputs_follow_the_disposal(&self, failure: Option<&Arc<Failure>>) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        for visible in self.outputs_failing_with_the_host() {
            match failure {
                Some(failure) => dropped.append(visible.fail_with_the_host(failure).0),
                None => visible.recover_with_the_host(),
            }
        }
        dropped
    }

    /// What failed the node, while it is `Failed`.
    fn failure(&self) -> Option<Arc<Failure>> {
        if self.visible_state().has_failed() { self.visible_state().error() } else { None }
    }

    /// What each output shows that fails with the node, by its `resilience` (spec §9.2).
    fn outputs_failing_with_the_host(&self) -> impl Iterator<Item = &VisibleState> {
        self.outputs()
            .iter()
            .filter(|cell: &&Arc<dyn AnyOutput>| cell.fails_with_the_host() && !cell.visible_state().is_ghost())
            .map(|cell: &Arc<dyn AnyOutput>| cell.visible_state())
    }

    /// Lets go of every load the node awaits, for itself or an output: it is being freed.
    pub(crate) fn drop_every_load(&self) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        for visible in self.every_visible_state() {
            dropped.append(visible.drop_every_load());
        }
        dropped
    }

    /// Whether the node, or an output of it, awaits a load, or one has landed whose value is not delivered yet.
    #[cfg(any(feature = "test-util", lithia_loom))]
    pub(crate) fn awaits_any_load(&self) -> bool {
        // In this order: a load counts as landing before it leaves its slot.
        self.every_visible_state().any(|visible: &VisibleState| visible.awaited.lock().is_some())
            || self.lifetime().loads_landing.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Stabilizes each one's state and error for its readers, as its `disposed` option shows a ghost; the newest stamp
    /// it moved, or none if nothing changed (spec §7.6).
    #[inline(always)]
    pub(crate) fn stabilize(&self) -> Stamp {
        let own: Stamp = self.visible_state().stabilize(self.identity().shape.disposed.0);
        self.outputs().iter().fold(own, |newest: Stamp, cell: &Arc<dyn AnyOutput>| {
            newest.max(cell.visible_state().stabilize(cell.disposed().0))
        })
    }

    /// The newest stamp a stabilization of any of them took.
    pub(crate) fn stabilized_stamp(&self) -> Stamp {
        self.every_visible_state()
            .map(|visible: &VisibleState| visible.stamps.stabilized_stamp())
            .max()
            .unwrap_or(Stamp::NONE)
    }

    /// Wakes the streams of each one's state and error, once no scheduling lock is held (spec §11.4 step 1).
    pub(crate) fn wake_state_streams(&self) {
        self.every_visible_state().for_each(|visible: &VisibleState| visible.stamps.wake());
    }
}
