// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Waves: writes a chain root delivered without framing, listed while their epochs may still be under way
//! (spec §7.2, Framing).

use std::sync::Arc;

use crate::engine::graph::epoch::Epoch;
use crate::engine::graph::ids::{EpochId, Stamp};
use crate::engine::graph::sched::Sched;
use crate::engine::graph::sub_nodes::SubNodesChanged;

/// A write delivered without framing: its epoch and the stamp its release carried (spec §7.2).
pub(crate) struct Wave {
    pub(crate) epoch: std::sync::Weak<Epoch>,
    pub(crate) id: EpochId,
    pub(crate) stamp: Stamp,
    /// The sub-nodes the write changed: framed again, it reaches the readers its release reached.
    pub(crate) sub_nodes: SubNodesChanged,
    /// A link or a seed framed it again: never again, though it stays listed while under way.
    pub(crate) reframed: bool,
}

impl Wave {
    /// Its epoch, while it has not settled.
    pub(crate) fn under_way(&self) -> Option<Arc<Epoch>> {
        #[cfg(test)]
        super::tests::CHECKS.with(|checks: &std::cell::Cell<usize>| checks.set(checks.get() + 1));
        if self.epoch.strong_count() == 0 {
            return None;
        }
        self.epoch.upgrade().filter(|epoch: &Arc<Epoch>| !epoch.has_settled())
    }
}

/// A chain root's writes delivered unframed whose epochs may still be under way, boxed by the first such write
/// (spec §7.2, Framing).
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
        // Epochs mostly settle in the order they were written in.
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

impl Sched {
    /// The writes delivered unframed at this chain root whose epochs may still be under way.
    pub(crate) fn waves(&self) -> &[Wave] {
        self.waves.as_deref().map_or(&[], |unframed: &UnframedWaves| unframed.waves.as_slice())
    }

    /// Lists the wave of a write delivered unframed (spec §7.2, Framing).
    pub(crate) fn add_wave(&mut self, wave: Wave) {
        let unframed: &mut UnframedWaves = self.waves.get_or_insert_with(Box::default);
        unframed.prune();
        unframed.waves.push(wave);
    }

    /// Takes the waves under way in `epoch`, or in any epoch if `epoch` is `None`, that were not taken before.
    pub(crate) fn take_waves(&mut self, epoch: Option<EpochId>) -> Vec<Wave> {
        let Some(unframed) =
            self.waves.as_deref_mut().filter(|unframed: &&mut UnframedWaves| !unframed.waves.is_empty())
        else {
            return Vec::new();
        };
        unframed.prune();
        let mut taken: Vec<Wave> = Vec::new();
        for wave in &mut unframed.waves {
            if !wave.reframed && epoch.is_none_or(|id: EpochId| wave.id == id) && wave.under_way().is_some() {
                // Taken once; still listed until its epoch settles, so `settled` waits for the write
                // while it is framed again (spec §7.2, Framing).
                wave.reframed = true;
                taken.push(Wave {
                    epoch: wave.epoch.clone(),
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
