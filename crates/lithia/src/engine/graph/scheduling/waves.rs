// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Waves: writes a chain root delivered without framing, listed while their propagation windows may still be under way
//! (spec §7.2, Framing).

use std::sync::Arc;

use crate::engine::graph::ids::{PropagationWindowId, Stamp};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::SchedulingState;
use crate::engine::graph::sub_nodes::SubNodesChanged;

/// A write delivered without framing: its propagation window and the stamp its release carried (spec §7.2).
pub(crate) struct Wave {
    pub(crate) window: std::sync::Weak<PropagationWindow>,
    pub(crate) id: PropagationWindowId,
    pub(crate) stamp: Stamp,
    /// The sub-nodes the write changed: framed again, it reaches the readers its release reached.
    pub(crate) sub_nodes: SubNodesChanged,
    /// A link or a seed framed it again: never again, though it stays listed while under way.
    pub(crate) reframed: bool,
}

impl Wave {
    /// Its propagation window, while it has not settled.
    pub(crate) fn under_way(&self) -> Option<Arc<PropagationWindow>> {
        #[cfg(test)]
        super::tests::CHECKS.with(|checks: &std::cell::Cell<usize>| checks.set(checks.get() + 1));
        if self.window.strong_count() == 0 {
            return None;
        }
        self.window.upgrade().filter(|window: &Arc<PropagationWindow>| !window.has_settled())
    }
}

/// A chain root's writes delivered unframed whose propagation windows may still be under way, boxed by the first such
/// write (spec §7.2, Framing).
#[derive(Default)]
pub(crate) struct UnframedWaves {
    pub(crate) waves: Vec<Wave>,
    /// Length of `waves` after its last prune; it is pruned whole again once twice as long.
    floor: usize,
}

impl UnframedWaves {
    /// Drops settled waves from the front, and from the whole list once it has doubled since its
    /// last prune, so a burst of writes no run has caught up with checks each wave a few times.
    fn prune(&mut self) {
        // Propagation windows mostly settle in the order they were written in.
        let settled: usize = self.waves.iter().take_while(|wave: &&Wave| wave.under_way().is_none()).count();
        self.waves.drain(..settled);
        if self.waves.len() >= 2 * self.floor.max(4) {
            self.waves.retain(|wave: &Wave| wave.under_way().is_some());
            self.floor = self.waves.len();
        } else {
            self.floor = self.floor.min(self.waves.len());
        }
    }
}

impl SchedulingState {
    /// The writes delivered unframed at this chain root whose propagation windows may still be under way.
    pub(crate) fn waves(&self) -> &[Wave] {
        self.waves.as_deref().map_or(&[], |unframed: &UnframedWaves| unframed.waves.as_slice())
    }

    /// Lists the wave of a write delivered unframed (spec §7.2, Framing).
    pub(crate) fn add_wave(&mut self, wave: Wave) {
        let unframed: &mut UnframedWaves = self.waves.get_or_insert_with(Box::default);
        unframed.prune();
        unframed.waves.push(wave);
    }

    /// Takes the waves under way in `window`, or in any propagation window if `window` is `None`, that were not taken
    /// before.
    pub(crate) fn take_waves(&mut self, window: Option<PropagationWindowId>) -> Vec<Wave> {
        let Some(unframed) =
            self.waves.as_deref_mut().filter(|unframed: &&mut UnframedWaves| !unframed.waves.is_empty())
        else {
            return Vec::new();
        };
        unframed.prune();
        let mut taken: Vec<Wave> = Vec::new();
        for wave in &mut unframed.waves {
            if !wave.reframed
                && window.is_none_or(|id: PropagationWindowId| wave.id == id)
                && wave.under_way().is_some()
            {
                // Taken once; still listed until its propagation window settles, so `settled` waits for the write
                // while it is framed again (spec §7.2, Framing).
                wave.reframed = true;
                taken.push(Wave {
                    window: wave.window.clone(),
                    id: wave.id,
                    stamp: wave.stamp,
                    sub_nodes: wave.sub_nodes.clone(),
                    reframed: true,
                });
            }
        }
        taken
    }
}
