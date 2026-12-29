// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node's body feeds: the node's own value and its outputs, each with a state, an error and a load of its own.
//! What happens to the body is the node's alone, and reaches an output only as its `resilience` says (spec §3.7 rule 5).

use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::{NodeId, RunId, Stamp};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::parts::Edge;
use crate::engine::graph::visible_state::VisibleState;
use crate::{Failure, Site};

/// The error of an output that fails with its disposed host-node (spec §10.5).
const HOST_DISPOSED: &str = "host disposed";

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

    /// Has the loads that `run` brought the node and its outputs go on as those of `next`, its run from now on (spec §4.7).
    pub(crate) fn loads_go_on_for(&self, run: RunId, next: RunId) {
        self.every_visible_state().for_each(|visible: &VisibleState| visible.loads_go_on_for(run, next));
    }

    /// A run of the body starts: the node is `Pending` until the body gives it a value or ends, and fails no more (spec
    /// §3.4, §8).
    #[inline]
    pub(crate) fn body_begins(&self) {
        self.visible_state().body_begins();
        self.outputs_follow_the_host();
    }

    /// The block of an async source starts, as a body does, but ends no failure: only a host-node fails it, as a field of
    /// it, and whether that has ended is the host-node's to say (spec §9.2).
    pub(crate) fn block_begins(&self) {
        self.visible_state().awaits_its_body();
        self.outputs_follow_the_host();
    }

    /// The body panicked, or its runtime shut down: the node fails by itself, until its next write (spec §9.1).
    pub(crate) fn body_failed(&self, failure: Failure) {
        self.visible_state().fail(failure);
        self.outputs_follow_the_host();
    }

    /// The node's parents fail it with `failure`, whatever its body gives it meanwhile (spec §9.2).
    pub(crate) fn parents_failed(&self, failure: Arc<Failure>) {
        self.visible_state().inherit(failure);
        self.outputs_follow_the_host();
    }

    /// The node's parents fail it no more: it shows what it does by itself (spec §9.2).
    pub(crate) fn parents_recovered(&self) {
        self.visible_state().inherit_no_more();
        self.outputs_follow_the_host();
    }

    /// Makes `change` to the node's own state, and its outputs follow (spec §9.2).
    #[inline]
    pub(crate) fn with_outputs_following<Changed>(&self, change: impl FnOnce() -> Changed) -> Changed {
        let changed: Changed = change();
        self.outputs_follow_the_host();
        changed
    }

    /// The outputs whose `resilience` says so fail while the node does, and with what fails it (spec §9.2).
    #[inline]
    fn outputs_follow_the_host(&self) {
        // A disposed host-node's go on without it.
        if self.outputs().is_empty() || self.visible_state().is_ghost() {
            return;
        }
        loop {
            let failure: Option<Arc<Failure>> = self.failure();
            self.outputs_inherit(failure.as_ref());
            // A load that lands and parents that fail share no lock: the last to change the state is followed, so an output
            // has the error its host-node ends with.
            if is_the_same(self.failure().as_deref(), failure.as_deref()) {
                return;
            }
        }
    }

    /// The outputs whose `resilience` says so fail as `failure`, or, without one, show what they do by themselves: they
    /// follow the node, or its disposal, whose failure is for good (spec §9.2, §10.5).
    pub(crate) fn outputs_inherit(&self, failure: Option<&Arc<Failure>>) {
        for visible in self.outputs_failing_with_the_host() {
            match failure {
                Some(failure) => visible.inherit(failure.clone()),
                None => visible.inherit_no_more(),
            }
        }
    }

    /// Whether the node failed by itself, or an output that fails with it did: what its last run gave is not all there
    /// (spec §9.2).
    pub(crate) fn failed_by_itself(&self) -> bool {
        self.visible_state().failed_by_itself()
            || self.outputs_failing_with_the_host().any(VisibleState::failed_by_itself)
    }

    /// The failure a disposal of the node, a ghost, gives those that fail with it, by its `disposed` option (spec §10.5).
    pub(crate) fn failure_of_its_disposal(&self) -> Option<Arc<Failure>> {
        self.identity().shape.ghost_fails().then(|| Arc::new(Failure::new(HOST_DISPOSED, *self.identity().site)))
    }

    /// What fails the fields that fail with the node: its own failure, or that of its disposal.
    pub(crate) fn failure_reaching_fields(&self) -> Option<Arc<Failure>> {
        if self.visible_state().is_ghost() { self.failure_of_its_disposal() } else { self.failure() }
    }

    /// What fails the node, while it is `Failed`.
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

/// Whether both are one failure, or none.
fn is_the_same(one: Option<&Failure>, other: Option<&Failure>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => one.is_the_same_as(other),
        (one, other) => one.is_none() && other.is_none(),
    }
}
