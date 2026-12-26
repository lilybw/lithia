// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run in flight and what it serves: the propagation windows it owes a release, and their records (spec §7.3,
//! §11.4).

use std::sync::Arc;

use crate::engine::graph::ids::{PropagationWindowId, RunId, Stamp};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::RunSchedule;
use crate::engine::graph::sets::WriterSet;
use crate::engine::run::control::RunControl;

/// One propagation window a run serves.
pub(crate) struct ServedPropagationWindow {
    pub(crate) window: Arc<PropagationWindow>,
    pub(crate) writers: WriterSet,
    /// Open-entry tokens held in `window`, closed when the run ends or suspends.
    pub(crate) tokens: u32,
    /// Children were released for `window`.
    pub(crate) released: bool,
    /// Change stamp to hand on to the children at release.
    pub(crate) carry: Stamp,
    /// The children were counted for this release, as for an entry's.
    pub(crate) children_counted: bool,
}

/// The run in flight on a node.
pub(crate) struct RunSlot {
    pub(crate) id: RunId,
    pub(crate) control: Arc<RunControl>,
    pub(crate) served: ServedList,
    /// Superseded: start a new run once this one has stopped.
    pub(crate) restart: bool,
    /// It took over a superseded run's propagation windows, and no poll of it that emitted has released yet: new input
    /// waits for that instead of superseding it, so a node always makes progress (spec §7.3 item 4).
    pub(crate) protected: bool,
}

impl RunSlot {
    /// A run that starts, serving `served`; `protected` if it takes over a superseded run's.
    pub(crate) fn new(id: RunId, control: Arc<RunControl>, served: ServedList, protected: bool) -> RunSlot {
        RunSlot { id, control, served, restart: false, protected }
    }
}

/// The propagation windows a run or a handover serves; mostly one, inline.
pub(crate) type ServedList = smallvec::SmallVec<[ServedPropagationWindow; 1]>;

/// Merges `incoming` into `list`, keeping one record per propagation window.
#[inline(always)]
pub(crate) fn merge_served(list: &mut ServedList, incoming: ServedPropagationWindow) {
    match list.iter_mut().find(|s: &&mut ServedPropagationWindow| s.window.id == incoming.window.id) {
        Some(existing) => {
            existing.tokens += incoming.tokens;
            existing.released = existing.released && incoming.released;
            existing.writers.union(&incoming.writers);
            existing.carry = existing.carry.max(incoming.carry);
            existing.children_counted |= incoming.children_counted;
        }
        None => list.push(incoming),
    }
}

impl RunSchedule {
    /// The unreleased record a run, or the handover to the next run, holds for `window`.
    pub(crate) fn owed_mut(&mut self, window: PropagationWindowId) -> Option<&mut ServedPropagationWindow> {
        if let Some(slot) = self.run_in_flight.as_mut()
            && let Some(served) =
                slot.served.iter_mut().find(|s: &&mut ServedPropagationWindow| s.window.id == window && !s.released)
        {
            return Some(served);
        }
        self.handover.iter_mut().find(|s: &&mut ServedPropagationWindow| s.window.id == window && !s.released)
    }

    /// Whether a run in flight, or the handover a superseded one left, still owes any propagation window.
    pub(crate) fn owes_any(&self) -> bool {
        let owed: &ServedList = match self.run_in_flight.as_ref() {
            Some(slot) => &slot.served,
            None => &self.handover,
        };
        owed.iter().any(|served: &ServedPropagationWindow| !served.released)
    }
}
