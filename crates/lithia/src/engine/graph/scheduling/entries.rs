// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's open entries, one per propagation window it is framed in, and what each is due (spec §7.2, §11.4).

use std::sync::Arc;

use crate::Site;
use crate::engine::graph::ids::{PropagationWindowId, Stamp};
use crate::engine::graph::node::Readers;
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::run_slot::ServedPropagationWindow;
use crate::engine::graph::scheduling::{RunSchedule, SchedulingState};
use crate::engine::graph::sets::{OwedParentReleases, WriterSet};
use crate::engine::graph::sub_nodes::SubNodesChanged;

/// A node's open entries in ascending propagation window order; most nodes hold none or one at a time.
#[derive(Default)]
pub(crate) struct OpenEntriesByPropagationWindow(Vec<(PropagationWindowId, OpenEntry)>);

impl OpenEntriesByPropagationWindow {
    fn position(&self, window: PropagationWindowId) -> Result<usize, usize> {
        self.0.binary_search_by_key(&window, |(id, _): &(PropagationWindowId, OpenEntry)| *id)
    }

    pub(crate) fn get(&self, window: &PropagationWindowId) -> Option<&OpenEntry> {
        self.position(*window).ok().map(|at: usize| &self.0[at].1)
    }

    pub(crate) fn get_mut(&mut self, window: &PropagationWindowId) -> Option<&mut OpenEntry> {
        self.position(*window).ok().map(|at: usize| &mut self.0[at].1)
    }

    pub(crate) fn contains_key(&self, window: &PropagationWindowId) -> bool {
        self.position(*window).is_ok()
    }

    /// The entry for `window`, made by `make` if there is none.
    #[inline(always)]
    pub(crate) fn get_or_insert_with(
        &mut self,
        window: PropagationWindowId,
        make: impl FnOnce() -> OpenEntry,
    ) -> &mut OpenEntry {
        let at: usize = match self.position(window) {
            Ok(at) => at,
            Err(at) => {
                // One entry at first, as most nodes hold: a backlog still doubles it, but a node that ran once
                // keeps one entry's buffer for life, not the four `Vec` starts with.
                if self.0.capacity() == 0 {
                    self.0.reserve_exact(1);
                }
                self.0.insert(at, (window, make()));
                at
            }
        };
        &mut self.0[at].1
    }

    pub(crate) fn remove(&mut self, window: &PropagationWindowId) -> Option<OpenEntry> {
        let at: usize = self.position(*window).ok()?;
        let (_, entry): (PropagationWindowId, OpenEntry) = self.0.remove(at);
        self.shrink();
        Some(entry)
    }

    /// Removes, in propagation window order, every entry `accept` takes, handing each to `take`.
    #[inline(always)]
    pub(crate) fn take_where(&mut self, mut accept: impl FnMut(&OpenEntry) -> bool, mut take: impl FnMut(OpenEntry)) {
        for (_, entry) in self.0.extract_if(.., |(_, entry): &mut (PropagationWindowId, OpenEntry)| accept(entry)) {
            take(entry);
        }
        self.shrink();
    }

    /// Lets go of a buffer a propagation window backlog grew, once it is empty again.
    fn shrink(&mut self) {
        if self.0.is_empty() && self.0.capacity() > 8 {
            self.0 = Vec::new();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&PropagationWindowId, &OpenEntry)> {
        self.0.iter().map(|(id, entry): &(PropagationWindowId, OpenEntry)| (id, entry))
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &PropagationWindowId> {
        self.0.iter().map(|(id, _): &(PropagationWindowId, OpenEntry)| id)
    }

    pub(crate) fn values(&self) -> impl DoubleEndedIterator<Item = &OpenEntry> {
        self.0.iter().map(|(_, entry): &(PropagationWindowId, OpenEntry)| entry)
    }
}

impl IntoIterator for OpenEntriesByPropagationWindow {
    type Item = (PropagationWindowId, OpenEntry);
    type IntoIter = std::vec::IntoIter<(PropagationWindowId, OpenEntry)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// What a node tracks for one propagation window it is framed in (spec §7.2).
pub(crate) struct OpenEntry {
    pub(crate) window: Arc<PropagationWindow>,
    /// Parents not yet released.
    pub(crate) owed_releases: OwedParentReleases,
    /// Writers on the chains that reached this entry.
    pub(crate) writers: WriterSet,
    /// Newest change stamp a release carried, or none.
    pub(crate) newest: Stamp,
    /// Change stamp to hand on to the children when this entry settles.
    pub(crate) carry: Stamp,
    /// What makes the node due in this propagation window besides a newer change, and whether it is runnable.
    pub(crate) due: RunReason,
    /// The written node at the head of the chain, for cut diagnostics.
    pub(crate) origin: Option<&'static Site>,
    /// Its children were counted for its release: framing, a seed or a link opened it.
    pub(crate) children_counted: bool,
}

bitflags::bitflags! {
    /// Why an entry's node runs in its propagation window besides a newer change, and how far deciding it got.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct RunReason: u8 {
        /// The node's first run is due in this propagation window.
        const FIRST = 1;
        /// A `lithia::reflow` is due in this propagation window.
        const REFLOW = 1 << 1;
        /// Run whatever the versions say (recovery from failed parents, ghost parent).
        const FORCE = 1 << 2;
        /// The writer check refused the node in this propagation window.
        const CUT = 1 << 3;
        /// Ready to be taken by the next run start.
        const RUNNABLE = 1 << 4;
        /// Held by the seed that opened it until that seed has framed its children (spec §7.2, Framing).
        const FRAMING = 1 << 5;
        /// A cut writer's rerun is due in this propagation window; `CUT` is the refusal that asks for one.
        const CUT_RERUN = 1 << 6;
    }
}

impl RunReason {
    /// Reasons a parent's failure does not cancel: recovery runs the node for them whatever the stamps say (spec §9.2).
    pub(crate) const OUTLASTING_A_FAILURE: RunReason =
        RunReason::FIRST.union(RunReason::REFLOW).union(RunReason::FORCE);

    /// Reasons a node runs for whatever the stamps say (spec §7.2).
    pub(crate) const WHATEVER_THE_STAMPS_SAY: RunReason = RunReason::OUTLASTING_A_FAILURE.union(RunReason::CUT_RERUN);

    /// Whether a reflow alone is due: no first run, no forced or cut rerun, and no change at `newest` after `ran_at`.
    pub(crate) fn is_reflow_only(self, newest: Stamp, ran_at: Stamp) -> bool {
        self & RunReason::WHATEVER_THE_STAMPS_SAY == RunReason::REFLOW && newest <= ran_at
    }
}

impl OpenEntry {
    pub(crate) fn new(window: Arc<PropagationWindow>) -> OpenEntry {
        OpenEntry {
            window,
            owed_releases: OwedParentReleases::new(),
            writers: WriterSet::new(),
            newest: Stamp::NONE,
            carry: Stamp::NONE,
            due: RunReason::empty(),
            origin: None,
            children_counted: true,
        }
    }

    /// Waiting on no parent and on no seed's framing, and not decided yet: `decide` may take it.
    pub(crate) fn is_undecided(&self) -> bool {
        self.owed_releases.is_empty() && !self.due.intersects(RunReason::RUNNABLE | RunReason::FRAMING)
    }

    /// Runnable and waiting on no parent: the next run start takes it.
    pub(crate) fn is_ready(&self) -> bool {
        self.due.contains(RunReason::RUNNABLE) && self.owed_releases.is_empty()
    }

    /// Due for a first run, a reflow, a forced rerun or a cut rerun: runnable whatever the stamps say (spec §7.2).
    pub(crate) fn runs_whatever_the_stamps_say(&self) -> bool {
        self.due.intersects(RunReason::WHATEVER_THE_STAMPS_SAY)
    }

    /// The reasons of the entry that a parent's failure does not cancel, which a cut rerun carries on (spec §7.4).
    pub(crate) fn reasons_outlasting_a_failure(&self) -> RunReason {
        self.due & RunReason::OUTLASTING_A_FAILURE
    }

    /// What a rerun in another propagation window is due for in the entry's place, besides its change (spec §7.2).
    pub(crate) fn reasons_to_rerun(&self) -> RunReason {
        self.due & RunReason::WHATEVER_THE_STAMPS_SAY
    }

    /// Due only for a reflow: no first run, no forced or cut rerun, no change newer than `ran_at`.
    pub(crate) fn reflow_only(&self, ran_at: Stamp) -> bool {
        self.due.is_reflow_only(self.newest, ran_at)
    }
}

impl SchedulingState {
    /// The entry for `window`, framed, opened with one of its tokens if there is none; with the edges of its children
    /// to frame in it, to every sub-node, unless an entry or a run owing the window counted them already (spec §7.2).
    pub(crate) fn open_entry(&mut self, window: &Arc<PropagationWindow>) -> (&mut OpenEntry, Option<Readers>) {
        let opened: bool = !self.body_run_state().entries.contains_key(&window.id);
        if opened {
            window.open_token();
        }
        // An entry an uncounted release opened, and a run owing the propagation window through one, counted no
        // child: framing marks them framed and goes on below (spec §7.2, Framing).
        let upgrade: bool =
            self.body_run_state().entries.get(&window.id).is_none_or(|entry: &OpenEntry| !entry.children_counted);
        let framed: Option<Readers> = if upgrade {
            let counted: Option<bool> =
                self.body_run_state().owed_mut(window.id).map(|record: &mut ServedPropagationWindow| {
                    let was: bool = record.children_counted;
                    record.children_counted = true;
                    was
                });
            (counted != Some(true)).then(|| self.readers(&SubNodesChanged::Every))
        } else {
            None
        };
        let entry: &mut OpenEntry =
            self.body_run_state().entries.get_or_insert_with(window.id, || OpenEntry::new(window.clone()));
        if upgrade && !opened {
            // Decided again once its children are framed, so no run releases them before.
            entry.due.remove(RunReason::RUNNABLE);
        }
        entry.children_counted = true;
        (entry, framed)
    }
}

impl RunSchedule {
    /// The entry for `window`, opened by an uncounted release with one of its tokens if there is none;
    /// framed only if a run owing the propagation window counted its children (spec §7.2, Releasing).
    pub(crate) fn open_unframed(&mut self, window: &Arc<PropagationWindow>) -> &mut OpenEntry {
        if !self.entries.contains_key(&window.id) {
            window.open_token();
            let framed: bool =
                self.owed_mut(window.id).is_some_and(|record: &mut ServedPropagationWindow| record.children_counted);
            let mut entry: OpenEntry = OpenEntry::new(window.clone());
            entry.children_counted = framed;
            return self.entries.get_or_insert_with(window.id, || entry);
        }
        self.entries.get_or_insert_with(window.id, || OpenEntry::new(window.clone()))
    }

    /// Whether a run is due and yet to start: none is in flight, and an entry is ready.
    pub(crate) fn has_a_run_to_start(&self) -> bool {
        self.run_in_flight.is_none() && self.entries.values().any(OpenEntry::is_ready)
    }
}
