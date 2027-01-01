// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run in flight and what it serves: the propagation windows it owes a release, and their records (spec §7.3,
//! §11.4).

use std::sync::Arc;

use crate::engine::graph::ids::{PropagationWindowId, RunId, Stamp};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::RunSchedule;
use crate::engine::graph::scheduling::entries::RunReason;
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
    /// Input that waits for it since its first poll released, one for each scope it came in (spec §7.2).
    pub(crate) waiting_input: Vec<WaitingInput>,
}

/// Input that came due while a run awaited: its propagation window settled at once, and the node reruns on it in a
/// child window of the newest so settled, once the run has emitted or ended (spec §7.2, §7.3 item 4).
pub(crate) struct WaitingInput {
    /// The newest propagation window it settled.
    pub(crate) window: Arc<PropagationWindow>,
    /// Writers on the chains it came by, which the rerun's chain goes on from.
    pub(crate) writers: WriterSet,
    /// The newest change it brought, which a run that starts before the rerun absorbs.
    pub(crate) newest: Stamp,
    /// What its entries were due for besides a change, which the rerun is due for in turn.
    pub(crate) due: RunReason,
}

impl WaitingInput {
    /// Whether it waits for the run that started at `ran_at` to end: a reflow brought it, and no newer change.
    pub(crate) fn is_reflow_only(&self, ran_at: Stamp) -> bool {
        self.due.is_reflow_only(self.newest, ran_at)
    }

    /// The record a superseded run hands on for it: its propagation window has been released, and its writers stay on
    /// the next run's chains there.
    pub(crate) fn into_released(self) -> ServedPropagationWindow {
        ServedPropagationWindow {
            window: self.window,
            writers: self.writers,
            tokens: 0,
            released: true,
            carry: Stamp::NONE,
            children_counted: true,
        }
    }
}

impl RunSlot {
    /// Whether an entry that is due waits for the run instead of superseding it: any while it is protected, and one due
    /// for a reflow alone (spec §7.2, During a run; §7.3 item 4).
    pub(crate) fn keeps_waiting(&self, reflow_only: bool) -> bool {
        self.protected || reflow_only
    }

    /// Keeps `input` until the run lets it go, folded into what came before it in its scope: the newest propagation
    /// window and the writers of all. A plain tokio task is a scope of its own, so input from each has its own record.
    pub(crate) fn keep_waiting_input(&mut self, input: WaitingInput) {
        let same_scope = |kept: &&mut WaitingInput| Arc::ptr_eq(&kept.window.scope, &input.window.scope);
        match self.waiting_input.iter_mut().find(same_scope) {
            Some(kept) => {
                kept.writers.union(&input.writers);
                kept.newest = kept.newest.max(input.newest);
                kept.due |= input.due;
                if input.window.id > kept.window.id {
                    kept.window = input.window;
                }
            }
            None => self.waiting_input.push(input),
        }
    }

    /// Whether what waits for the run now waits for what its body awaits: its first poll has released, and nothing has
    /// stopped it.
    pub(crate) fn has_released(&self) -> bool {
        !self.restart && !self.control.is_cancelled() && !self.owes_a_release()
    }

    /// Whether a run is due once it has ended or emitted: it was superseded, or input waits for it.
    pub(crate) fn has_a_successor_due(&self) -> bool {
        self.restart || !self.waiting_input.is_empty()
    }

    /// Whether its first poll has yet to release, though it took over only propagation windows released before, or it
    /// still owes one of those it serves a release (spec §7.2).
    pub(crate) fn owes_a_release(&self) -> bool {
        !self.control.first_release_done()
            || self.served.iter().any(|served: &ServedPropagationWindow| !served.released)
    }
}

impl RunSlot {
    /// A run that starts, serving `served`; `protected` if it takes over a superseded run's.
    pub(crate) fn new(id: RunId, control: Arc<RunControl>, served: ServedList, protected: bool) -> RunSlot {
        RunSlot { id, control, served, restart: false, protected, waiting_input: Vec::new() }
    }
}

/// The propagation windows a run or a handover serves, in window order; mostly one, inline.
pub(crate) type ServedList = smallvec::SmallVec<[ServedPropagationWindow; 1]>;

/// The first polls of loads yet to end, and the propagation windows that wait for those alone: a run that has released
/// took their change in, and may have handed over a load whose value is there at once (spec §3.6, §7.2).
#[derive(Default)]
pub(crate) struct FirstPollsDue {
    pub(crate) count: u32,
    pub(crate) served: ServedList,
}

/// Merges `incoming` into `list`, keeping one record per propagation window.
#[inline(always)]
pub(crate) fn merge_served(list: &mut ServedList, incoming: ServedPropagationWindow) {
    match list.binary_search_by_key(&incoming.window.id, |s: &ServedPropagationWindow| s.window.id) {
        Ok(at) => {
            let existing: &mut ServedPropagationWindow = &mut list[at];
            existing.tokens += incoming.tokens;
            existing.released = existing.released && incoming.released;
            existing.writers.union(&incoming.writers);
            existing.carry = existing.carry.max(incoming.carry);
            existing.children_counted |= incoming.children_counted;
        }
        Err(at) => list.insert(at, incoming),
    }
}

/// The record of `window` in `list` that still owes a release.
fn unreleased_mut(list: &mut ServedList, window: PropagationWindowId) -> Option<&mut ServedPropagationWindow> {
    let at: usize = list.binary_search_by_key(&window, |s: &ServedPropagationWindow| s.window.id).ok()?;
    Some(&mut list[at]).filter(|s: &&mut ServedPropagationWindow| !s.released)
}

impl RunSchedule {
    /// The unreleased record a run, the handover to the next run or the first polls still due hold for `window`.
    pub(crate) fn owed_mut(&mut self, window: PropagationWindowId) -> Option<&mut ServedPropagationWindow> {
        if let Some(slot) = self.run_in_flight.as_mut()
            && let Some(served) = unreleased_mut(&mut slot.served, window)
        {
            return Some(served);
        }
        unreleased_mut(&mut self.handover, window)
            .or_else(|| unreleased_mut(&mut self.first_polls_due.as_mut()?.served, window))
    }

    /// Whether a run in flight, the handover a superseded one left or a load's first poll still owes a release.
    pub(crate) fn owes_a_release(&self) -> bool {
        self.first_poll_is_due()
            || match self.run_in_flight.as_ref() {
                Some(slot) => slot.owes_a_release(),
                None => self.handover.iter().any(|served: &ServedPropagationWindow| !served.released),
            }
    }

    /// Whether the first poll of a load the node awaits has yet to end.
    pub(crate) fn first_poll_is_due(&self) -> bool {
        self.first_polls_due.as_deref().is_some_and(|due: &FirstPollsDue| due.count > 0)
    }

    /// The records `window`, whose change a run took in, waits among for what that run gives: that run's or its
    /// successor's until it has released, or else those of the first polls due; none once nothing is owed (spec §7.2).
    pub(crate) fn owing_a_release(&mut self, window: PropagationWindowId) -> Option<&mut ServedList> {
        let of_a_run: Option<&mut ServedList> = match self.run_in_flight.as_mut() {
            Some(slot) => slot.owes_a_release().then_some(&mut slot.served),
            None => Some(&mut self.handover).filter(|handover: &&mut ServedList| {
                handover.iter().any(|served: &ServedPropagationWindow| !served.released)
            }),
        };
        let holds_the_window = |list: &ServedList| {
            list.iter().any(|served: &ServedPropagationWindow| served.window.id == window && !served.released)
        };
        // A run that has yet to release may have handed its loads over already, whose polls end after it has.
        let of_the_first_polls: Option<&mut ServedList> = self
            .first_polls_due
            .as_deref_mut()
            .filter(|due: &&mut FirstPollsDue| due.count > 0)
            .map(|due: &mut FirstPollsDue| &mut due.served);
        if of_the_first_polls.is_none() || of_a_run.as_deref().is_some_and(holds_the_window) {
            return of_a_run;
        }
        of_the_first_polls
    }
}
