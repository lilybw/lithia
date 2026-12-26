// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node's body feeds: the node's own value and its outputs, each with a state, an error and a load of its own.
//! What happens to the body happens to each of them; a wait or a failure of one is its own (spec §3.7 rule 5).

use std::sync::Arc;

use crate::Failure;
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::load::{DroppedLoads, Load, LoadOwner};
use crate::engine::graph::node::AnyNode;
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::visible_state::VisibleState;

impl dyn AnyNode {
    /// What the output at `output` shows, or the node itself.
    #[inline]
    pub(crate) fn visible_state_of(&self, output: Option<u32>) -> &VisibleState {
        output
            .and_then(|index: u32| self.outputs().get(index as usize))
            .map_or(self.visible_state(), |cell: &Arc<dyn AnyOutput>| cell.visible_state())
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
        self.every_visible_state().for_each(VisibleState::begin_run);
    }

    /// The body awaits something: the `Pending` of what it has not emitted may be stabilized (spec §7.6).
    pub(crate) fn body_suspended(&self) {
        self.every_visible_state().for_each(VisibleState::show_pending);
    }

    /// The body has ended: each is `Ready`, with the value it had where the run emitted none, but for those that failed
    /// or await a load (spec §3.6, §3.7 rule 5).
    #[inline]
    pub(crate) fn body_ended(&self) {
        self.every_visible_state().for_each(VisibleState::body_ended);
    }

    /// The body panicked, or its runtime shut down: each fails, and the loads of the run go (spec §9.1).
    pub(crate) fn body_failed(&self, failure: Failure, dropped: &mut DroppedLoads) {
        let failure: Arc<Failure> = Arc::new(failure);
        for visible in self.every_visible_state() {
            dropped.add(visible.drop_load(|load: &Load| load.owner == LoadOwner::Body));
            visible.fail(failure.clone());
        }
    }

    /// The block that fed the node was replaced by a write to the node's own value: its outputs are fed no more, and
    /// what the block awaited for them goes (spec §3.7 rule 4).
    pub(crate) fn outputs_lose_their_body(&self, dropped: &mut DroppedLoads) {
        for cell in self.outputs() {
            dropped.add(cell.visible_state().drop_load(|load: &Load| load.owner == LoadOwner::Body));
            cell.visible_state().body_ended();
        }
    }

    /// Lets go of every load the node awaits, for itself or an output: it was disposed or is being freed.
    pub(crate) fn drop_every_load(&self) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        for visible in self.every_visible_state() {
            dropped.add(visible.drop_load(|_: &Load| true));
        }
        dropped
    }

    /// Whether the node, or an output of it, awaits a load.
    #[cfg(any(feature = "test-util", lithia_loom))]
    pub(crate) fn awaits_any_load(&self) -> bool {
        self.every_visible_state().any(|visible: &VisibleState| visible.awaited.lock().is_some())
    }

    /// Stabilizes each one's state and error for its readers, as the `disposed` option shows a ghost; the newest stamp
    /// it moved, or none if nothing changed (spec §7.6).
    #[inline(always)]
    pub(crate) fn stabilize(&self) -> Stamp {
        let ghost: crate::api::options::disposed::Ghost = self.identity().shape.disposed.0;
        self.outputs().iter().fold(self.visible_state().stabilize(ghost), |newest: Stamp, cell: &Arc<dyn AnyOutput>| {
            newest.max(cell.visible_state().stabilize(ghost))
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
