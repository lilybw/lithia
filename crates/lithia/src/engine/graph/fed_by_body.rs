// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node's body feeds: the node's own value and its outputs, each with a state, an error and a load of its own.
//! What happens to the body happens to each of them; a wait or a failure of one is its own (spec §3.7 rule 5).

use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::{RunId, Stamp};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::parts::Edge;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::{Failure, Site};

/// Whether two nodes hold the same failure.
fn is_same(one: &Option<Arc<Failure>>, other: &Option<Arc<Failure>>) -> bool {
    one.as_ref().zip(other.as_ref()).is_some_and(|(one, other): (&Arc<Failure>, &Arc<Failure>)| Arc::ptr_eq(one, other))
}

impl dyn AnyNode {
    /// What the output at `output` shows, or the node itself.
    #[inline]
    pub(crate) fn visible_state_of(&self, output: Option<u32>) -> &VisibleState {
        output
            .and_then(|index: u32| self.outputs().get(index as usize))
            .map_or(self.visible_state(), |cell: &Arc<dyn AnyOutput>| cell.visible_state())
    }

    /// Whether `sub_node` is an output's that was disposed: no edge to it supports or frees a child (spec §10.4).
    pub(crate) fn is_of_a_disposed_output(&self, sub_node: SubNode) -> bool {
        sub_node.output().is_some_and(|index: u32| self.visible_state_of(Some(index)).is_ghost())
    }

    /// Whether the node depends on something of its parent `parent` that is not disposed (spec §10.4).
    pub(crate) fn depends_on_a_live_part_of(&self, parent: &NodeRef) -> bool {
        !parent.visible_state().is_ghost()
            && self.edges().iter().any(|edge: &Edge| {
                edge.parent == parent.identity().id && !parent.is_of_a_disposed_output(edge.sub_node)
            })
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

    /// A run of the body starts: each is `Pending` until the body emits it or ends (spec §3.4, §8).
    #[inline]
    pub(crate) fn body_begins(&self) {
        self.every_visible_state().for_each(VisibleState::body_begins);
    }

    /// The body awaits something: the `Pending` of what it has not emitted may be stabilized (spec §7.6).
    pub(crate) fn body_suspended(&self) {
        self.every_visible_state().for_each(VisibleState::show_pending);
    }

    /// The run `run` of the body has ended: each is `Ready`, with the value it had where the run emitted none, but for
    /// those that failed or await a load of it; what earlier runs left the others to await goes (spec §3.6, §3.7 rule 5).
    #[inline]
    pub(crate) fn body_ended(&self, run: RunId, dropped: &mut DroppedLoads) {
        for visible in self.every_visible_state() {
            dropped.append(visible.body_ended(run));
        }
    }

    /// The body panicked, or its runtime shut down: each fails, whatever landed before, and what the body's runs handed
    /// over goes (spec §9.1).
    pub(crate) fn body_failed(&self, failure: Failure, dropped: &mut DroppedLoads) {
        let failure: Arc<Failure> = Arc::new(failure);
        for visible in self.every_visible_state() {
            dropped.append(visible.drop_loads_of_the_body());
            visible.fail(failure.clone());
        }
    }

    /// The node's parents fail it, and its outputs with it, but for an output that failed by its own load, which stays as
    /// it is; what the body's runs handed over goes, as a run under way does (spec §9.2).
    pub(crate) fn parents_failed(&self, failure: Arc<Failure>, dropped: &mut DroppedLoads) {
        let before: Option<Arc<Failure>> = self.visible_state().error();
        dropped.append(self.visible_state().drop_loads_of_the_body());
        self.visible_state().fail(failure.clone());
        for cell in self.outputs() {
            let visible: &VisibleState = cell.visible_state();
            dropped.append(visible.drop_loads_of_the_body());
            let failed_alone: bool = visible.phase() & phase::FAILED != 0 && !is_same(&visible.error(), &before);
            if !failed_alone {
                visible.fail(failure.clone());
            }
        }
    }

    /// The node's parents fail it no more, and nothing changed since its last run: it is restored as it was, with the
    /// outputs that failed with it (spec §9.2).
    pub(crate) fn parents_recovered(&self) {
        let failure: Option<Arc<Failure>> = self.visible_state().error();
        for visible in self.every_visible_state().filter(|visible: &&VisibleState| is_same(&visible.error(), &failure))
        {
            visible.succeed(phase::FAILED);
        }
    }

    /// The block that fed the node was replaced by a write to the node's own value: its outputs are fed no more, and
    /// what the block handed them goes (spec §3.7 rule 4).
    pub(crate) fn outputs_lose_their_body(&self, dropped: &mut DroppedLoads) {
        for cell in self.outputs() {
            dropped.append(cell.visible_state().drop_loads_of_the_body());
            // No run is left to give it a value, so what it awaits now came from outside.
            dropped.append(cell.visible_state().body_ended(RunId::NONE));
        }
    }

    /// Lets go of every load the node awaits, for itself or an output: it was disposed or is being freed.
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
            || self.diagnostics().loads_landing.load(std::sync::atomic::Ordering::SeqCst) > 0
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
