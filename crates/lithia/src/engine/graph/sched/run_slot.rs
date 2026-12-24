// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run in flight and what it serves: the epochs it owes a release, and their records (spec §7.3, §11.4).

use std::sync::Arc;

use crate::engine::graph::epoch::Epoch;
use crate::engine::graph::ids::{EpochId, RunId, Stamp};
use crate::engine::graph::sched::RunSchedule;
use crate::engine::graph::sets::WriterSet;
use crate::engine::run::control::RunControl;

/// One epoch a run serves.
pub(crate) struct Served {
    pub(crate) epoch: Arc<Epoch>,
    pub(crate) writers: WriterSet,
    /// Open-entry tokens held in `epoch`, closed when the run ends or suspends.
    pub(crate) tokens: u32,
    /// Children were released for `epoch`.
    pub(crate) released: bool,
    /// Change stamp to hand on to the children at release.
    pub(crate) carry: Stamp,
    /// The children were counted for this release, as for an entry's.
    pub(crate) framed: bool,
}

/// The run in flight on a node.
pub(crate) struct RunSlot {
    pub(crate) id: RunId,
    pub(crate) shared: Arc<RunControl>,
    pub(crate) served: ServedList,
    /// Superseded: start a new run once this one has stopped.
    pub(crate) restart: bool,
    /// It took over a superseded run's epochs, and no poll of it that emitted has released yet: new input waits for
    /// that instead of superseding it, so a node always makes progress (spec §7.3 item 4).
    pub(crate) protected: bool,
}

/// Merges `incoming` into `list`, keeping one record per epoch.
/// The epochs a run or a handover serves; mostly one, inline.
pub(crate) type ServedList = smallvec::SmallVec<[Served; 1]>;

pub(crate) fn merge_served(list: &mut ServedList, incoming: Served) {
    match list.iter_mut().find(|s: &&mut Served| s.epoch.id == incoming.epoch.id) {
        Some(existing) => {
            existing.tokens += incoming.tokens;
            existing.released = existing.released && incoming.released;
            existing.writers.union(&incoming.writers);
            existing.carry = existing.carry.max(incoming.carry);
            existing.framed |= incoming.framed;
        }
        None => list.push(incoming),
    }
}

impl RunSchedule {
    /// The unreleased record a run, or the handover to the next run, holds for `epoch`.
    pub(crate) fn owed_mut(&mut self, epoch: EpochId) -> Option<&mut Served> {
        if let Some(slot) = self.run.as_mut()
            && let Some(served) = slot.served.iter_mut().find(|s: &&mut Served| s.epoch.id == epoch && !s.released)
        {
            return Some(served);
        }
        self.handover.iter_mut().find(|s: &&mut Served| s.epoch.id == epoch && !s.released)
    }

    /// Whether a run in flight, or the handover a superseded one left, still owes any epoch.
    pub(crate) fn owes_any(&self) -> bool {
        let owed: &ServedList = match self.run.as_ref() {
            Some(slot) => &slot.served,
            None => &self.handover,
        };
        owed.iter().any(|served: &Served| !served.released)
    }
}
