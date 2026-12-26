// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run in flight and what it serves: the propagation windows it owes a release, and their records (spec §7.3,
//! §11.4).

use std::sync::Arc;

use crate::engine::graph::ids::{PropagationWindowId, RunId, Stamp};
use crate::engine::graph::load::Load;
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

/// The loads of a run under way; mostly one, inline.
pub(crate) type LoadsOfRun = smallvec::SmallVec<[LoadOfRun; 1]>;

/// A load of a run under way: handed over, and its task not ended.
pub(crate) struct LoadOfRun {
    pub(crate) load: Arc<Load>,
    /// Handed over by the poll that would have ended its run's protection, which lasts until the load has ended.
    pub(crate) keeps_protection: bool,
}

/// The run in flight on a node: from its start until its body has ended, and every load it handed over.
pub(crate) struct RunSlot {
    pub(crate) id: RunId,
    pub(crate) control: Arc<RunControl>,
    pub(crate) served: ServedList,
    /// Superseded: start a new run once this one has stopped.
    pub(crate) restart: bool,
    /// It took over a superseded run's propagation windows, and no poll of it that emitted has released yet, or a load
    /// that poll handed over is under way: new input waits for that instead of superseding it, so a node always makes
    /// progress (spec §7.3 item 4).
    pub(crate) protected: bool,
    /// Its body has returned.
    pub(crate) body_ended: bool,
    pub(crate) loads: LoadsOfRun,
}

impl RunSlot {
    /// A run that starts, serving `served`; `protected` if it takes over a superseded run's.
    pub(crate) fn new(id: RunId, control: Arc<RunControl>, served: ServedList, protected: bool) -> RunSlot {
        RunSlot { id, control, served, restart: false, protected, body_ended: false, loads: LoadsOfRun::new() }
    }

    /// `loads`, which one poll handed over, are under way from now on.
    pub(crate) fn starts(&mut self, loads: Vec<Arc<Load>>) {
        let keeps_protection: bool = self.protected && !self.is_kept_by_a_load();
        self.loads.extend(loads.into_iter().map(|load: Arc<Load>| LoadOfRun { load, keeps_protection }));
    }

    /// `load` is under way no more; whether it was the last to keep the run protected.
    pub(crate) fn ends(&mut self, load: &Arc<Load>) -> bool {
        let at: Option<usize> = self.loads.iter().position(|known: &LoadOfRun| Arc::ptr_eq(&known.load, load));
        let ended: Option<LoadOfRun> = at.map(|at: usize| self.loads.swap_remove(at));
        ended.is_some_and(|ended: LoadOfRun| ended.keeps_protection) && !self.is_kept_by_a_load()
    }

    /// Whether a load under way keeps the run protected.
    pub(crate) fn is_kept_by_a_load(&self) -> bool {
        self.loads.iter().any(|known: &LoadOfRun| known.keeps_protection)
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
