// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Waves: writes a chain root delivered without framing, listed while their epochs may still be under way
//! (spec §7.2, Framing).

use std::sync::Arc;

use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::epoch::Epoch;
use crate::engine::graph::ids::{EpochId, Stamp};
use crate::engine::graph::sched::Sched;

/// A write delivered without framing: its epoch and the stamp its release carried (spec §7.2).
pub(crate) struct Wave {
    pub(crate) epoch: std::sync::Weak<Epoch>,
    pub(crate) id: EpochId,
    pub(crate) stamp: Stamp,
    /// The sub-nodes the write changed: framed again, it reaches the readers its release reached.
    pub(crate) sub_nodes: SubNodeSet,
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

impl Sched {
    /// Lists the wave of a write delivered unframed (spec §7.2, Framing).
    pub(crate) fn add_wave(&mut self, wave: Wave) {
        self.prune_waves();
        self.waves.push(wave);
    }

    /// Drops settled waves from the front, and from the whole list once it has doubled since its
    /// last prune, so a burst of writes no run has caught up with checks each wave a few times.
    fn prune_waves(&mut self) {
        // Epochs mostly settle in the order they were written in.
        let settled: usize = self.waves.iter().take_while(|wave: &&Wave| wave.under_way().is_none()).count();
        self.waves.drain(..settled);
        if self.waves.len() >= 2 * self.waves_floor.max(4) {
            self.waves.retain(|wave: &Wave| wave.under_way().is_some());
            self.waves_floor = self.waves.len();
        } else {
            self.waves_floor = self.waves_floor.min(self.waves.len());
        }
    }

    /// Takes the waves under way in `epoch`, or in any epoch if `epoch` is `None`, that were not taken before.
    pub(crate) fn take_waves(&mut self, epoch: Option<EpochId>) -> Vec<Wave> {
        if self.waves.is_empty() {
            return Vec::new();
        }
        self.prune_waves();
        let mut taken: Vec<Wave> = Vec::new();
        for wave in &mut self.waves {
            if !wave.reframed && epoch.is_none_or(|id: EpochId| wave.id == id) && wave.under_way().is_some() {
                // Taken once; still listed until its epoch settles, so `settled` waits for the write
                // while it is framed again (spec §7.2, Framing).
                wave.reframed = true;
                taken.push(Wave {
                    epoch: wave.epoch.clone(),
                    id: wave.id,
                    stamp: wave.stamp,
                    sub_nodes: wave.sub_nodes,
                    reframed: true,
                });
            }
        }
        taken
    }
}
