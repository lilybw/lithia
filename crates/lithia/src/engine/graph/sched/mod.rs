// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's scheduling state and its lock: entries, the run slot, the epochs it owes (spec §7, §11.4).

pub(crate) mod entries;
pub(crate) mod run_slot;
pub(crate) mod subscribers;
#[cfg(test)]
mod tests;
pub(crate) mod waves;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::MutexGuard;

use crate::engine::graph::epoch::Epochs;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{EpochId, NodeId, Stamp};
use crate::engine::graph::keyed::{self, KeyedSet};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::sched::entries::{Entries, Entry, RunReason};
use crate::engine::graph::sched::run_slot::{RunSlot, Served, ServedList};
use crate::engine::graph::sched::subscribers::Subscribers;
use crate::engine::graph::sched::waves::Wave;

/// Scheduler state of one node, guarded by its scheduling lock.
pub(crate) struct Sched {
    /// Open entries not taken by a run, one per epoch the node is framed in.
    pub(crate) entries: Entries,
    /// The run in flight, if any.
    pub(crate) run: Option<RunSlot>,
    /// Epochs a superseded run served, handed to the next run.
    pub(crate) handover: ServedList,
    /// A run task was spawned and has not started yet.
    pub(crate) queued: bool,
    /// Created, but its creation has not been delivered yet.
    pub(crate) unseeded: bool,
    /// Clock stamp when the last run started.
    pub(crate) ran_at: Stamp,
    /// Children by id, held weakly; a freed child removes itself, without a scan of the others.
    pub(crate) subscribers: Subscribers,
    /// What `lithia::testing::settled` follows from this node; only `testing::trace` touches it.
    pub(crate) trace: crate::testing::trace::Trace,
    /// The generation: nodes the runs created without a key, held until the next run is decided.
    pub(crate) generation: Vec<NodeRef>,
    /// The generation's keyed nodes; a release hands them to the holdover.
    pub(crate) keyed: KeyedSet,
    /// Keyed nodes of released generations, held until a run ends without being superseded.
    pub(crate) holdover: KeyedSet,
    /// The lineage a top-level node's creations descend from, made at its first creation.
    pub(crate) root_lineage: Option<Arc<Lineage>>,
    /// Disposed: creations under this node get no creator.
    pub(crate) closed: bool,
    /// A stopped run's generation is being released; the node is not quiet until it is.
    pub(crate) releasing: bool,
    /// Failed through its parents rather than its own panic.
    pub(crate) failed_by_parents: bool,
    /// Nodes this node created that wait for it to decide them before they run.
    pub(crate) gated: Vec<(NodeId, WeakNodeRef)>,
    /// Epochs whose writes by this node's lineage its next run leaves alone, as a cut writer's
    /// rerun does (spec §7.4); read when that run starts, so writes recorded after the cut count.
    pub(crate) suppress_in: Epochs,
    /// Epochs that became ready while a `batches: WHOLE` node waited, since its last run started.
    pub(crate) whole_deferred: u32,
    /// Run starts in the current window, for the rerun-rate warning (spec §12).
    pub(crate) rate: crate::engine::diag::RateWindow,
    /// On a chain root: no node below has two parents or `batches: WHOLE`, so a write may go
    /// unframed (spec §7.2, Framing).
    pub(crate) solo: bool,
    /// On a chain root: writes delivered unframed whose epochs may still be under way.
    pub(crate) waves: Vec<Wave>,
    /// Length of `waves` after its last prune; it is pruned whole again once twice as long.
    waves_floor: usize,
    /// The trial deletion that has claimed the node; its settling waits for the trial (spec §10.1).
    pub(crate) claim: Option<std::sync::Arc<crate::engine::lifetime::support::trial::Trial>>,
    /// What a claimed node's settling left for its trial: `crate::engine::lifetime::support::OWED_*`.
    pub(crate) owed: u8,
    /// Its writer edges count on its targets: set once it registered as their writer.
    pub(crate) registered: bool,
}

/// Creations a creator let go of, by their place in the list a release appended them to; each takes back its
/// creation edge before the creator's lock is released (`support::edges::creations_lost`, H1 of `Lifetimes.tla`).
#[must_use = "creations let go of take back their edges under their creator's lock"]
pub(crate) struct LetGo(std::ops::Range<usize>);

impl LetGo {
    /// The nodes let go of, in `list`, the list they were appended to.
    pub(crate) fn of<'a>(&self, list: &'a [NodeRef]) -> &'a [NodeRef] {
        &list[self.0.clone()]
    }
}

/// A node's scheduling lock, held; debug builds check the lock's invariants (spec §11.4) as it
/// is released. `let guard: SchedGuard<'_> = header.lock_sched();`
pub(crate) struct SchedGuard<'a>(MutexGuard<'a, Sched>);

impl<'a> SchedGuard<'a> {
    pub(crate) fn new(guard: MutexGuard<'a, Sched>) -> SchedGuard<'a> {
        SchedGuard(guard)
    }
}

impl std::ops::Deref for SchedGuard<'_> {
    type Target = Sched;

    fn deref(&self) -> &Sched {
        &self.0
    }
}

impl std::ops::DerefMut for SchedGuard<'_> {
    fn deref_mut(&mut self) -> &mut Sched {
        &mut self.0
    }
}

impl Drop for SchedGuard<'_> {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        if !std::thread::panicking() {
            self.0.check();
        }
    }
}

impl Sched {
    /// Panics unless the lock's invariants hold: entries in epoch order, a runnable entry waiting on
    /// no parent, an unreleased obligation holding a token, and a handover only while no run is in flight.
    #[cfg(debug_assertions)]
    fn check(&self) {
        let mut previous: Option<EpochId> = None;
        for (id, entry) in self.entries.iter() {
            assert!(previous.is_none_or(|before: EpochId| before < *id), "lithia: entries out of epoch order");
            assert_eq!(*id, entry.epoch.id, "lithia: an entry filed under another epoch");
            assert!(
                !entry.due.contains(RunReason::RUNNABLE) || entry.waiting.is_empty(),
                "lithia: a runnable entry still waits on a parent"
            );
            previous = Some(*id);
        }
        let served: &[Served] = self.run.as_ref().map_or(&[], |slot: &RunSlot| slot.served.as_slice());
        for record in served.iter().chain(&self.handover) {
            assert!(record.released || record.tokens > 0, "lithia: an unreleased obligation holds no token");
        }
        assert!(self.run.is_none() || self.handover.is_empty(), "lithia: a handover beside a run in flight");
    }

    pub(crate) fn new(unseeded: bool) -> Sched {
        Sched {
            entries: Entries::default(),
            run: None,
            handover: ServedList::new(),
            queued: false,
            unseeded,
            ran_at: Stamp::NONE,
            subscribers: Subscribers::new(),
            trace: crate::testing::trace::Trace::new(),
            generation: Vec::new(),
            keyed: KeyedSet::default(),
            holdover: KeyedSet::default(),
            root_lineage: None,
            closed: false,
            releasing: false,
            failed_by_parents: false,
            gated: Vec::new(),
            suppress_in: Vec::new(),
            whole_deferred: 0,
            rate: crate::engine::diag::RateWindow::new(),
            solo: true,
            waves: Vec::new(),
            waves_floor: 0,
            claim: None,
            owed: 0,
            registered: false,
        }
    }

    /// Whether this node, as `child`'s creator, may still replace it or keep it: an entry it has not
    /// decided, a run it will start or restart, or a run under way that has not reclaimed `child`.
    pub(crate) fn decides(&self, child: &Header) -> bool {
        let undecided_entry: bool = self.entries.values().any(|entry: &Entry| !entry.due.contains(RunReason::RUNNABLE));
        let next_run: bool = self.run.is_none()
            && (self.queued
                || !self.handover.is_empty()
                || self.entries.values().any(|entry: &Entry| entry.due.contains(RunReason::RUNNABLE)));
        let restart: bool = self.run.as_ref().is_some_and(|slot: &RunSlot| slot.restart);
        undecided_entry || next_run || restart || child.keyed.undecided.load(Ordering::SeqCst)
    }

    /// Releases the generation: unkeyed nodes into `out`, keyed ones into the holdover; the unkeyed ones are let go of.
    pub(crate) fn take_generation(&mut self, out: &mut Vec<NodeRef>) -> LetGo {
        let from: usize = out.len();
        // Most runs create nothing: no member to mark undecided, nothing to move (spec §10.1).
        if self.generation.is_empty() && self.keyed.is_empty() {
            return LetGo(from..from);
        }
        if !self.generation.is_empty() {
            self.lose_creations();
        }
        // Undecided until the release lands: a run of theirs must not start in between.
        for node in &self.generation {
            node.header().keyed.undecided.store(true, Ordering::SeqCst);
        }
        out.append(&mut self.generation);
        let keyed: KeyedSet = std::mem::take(&mut self.keyed);
        for node in keyed.iter() {
            node.header().keyed.undecided.store(true, Ordering::SeqCst);
        }
        self.holdover.merge(keyed);
        LetGo(from..out.len())
    }

    /// Releases everything the node's runs hold into `out`, all of it let go of: generation, keyed nodes and holdover.
    pub(crate) fn release_all(&mut self, out: &mut Vec<NodeRef>) -> LetGo {
        self.lose_creations();
        let from: usize = out.len();
        out.append(&mut self.generation);
        self.keyed.drain_into(out);
        self.holdover.drain_into(out);
        LetGo(from..out.len())
    }

    /// Every node the node's runs hold.
    pub(crate) fn creations(&self) -> impl Iterator<Item = &NodeRef> {
        self.generation.iter().chain(self.keyed.iter()).chain(self.holdover.iter())
    }

    /// Lets go of the holdover's keyed nodes into `out`.
    pub(crate) fn drain_holdover(&mut self, out: &mut Vec<NodeRef>) -> LetGo {
        let from: usize = out.len();
        if !self.holdover.is_empty() {
            self.lose_creations();
            self.holdover.drain_into(out);
        }
        LetGo(from..out.len())
    }

    /// Records that creation edges go: a trial that claimed this node may have counted them (spec §10.1).
    pub(crate) fn lose_creations(&self) {
        if let Some(trial) = &self.claim {
            trial.lost_edges();
        }
    }

    /// Removes one held node, wherever it is held, and lets go of it.
    #[must_use = "a creation let go of takes back its edge under its creator's lock"]
    pub(crate) fn remove_creation(&mut self, id: NodeId) -> Option<NodeRef> {
        self.lose_creations();
        match self.generation.iter().position(|member: &NodeRef| member.header().id == id) {
            Some(at) => Some(self.generation.swap_remove(at)),
            None => self.keyed.remove(id).or_else(|| self.holdover.remove(id)),
        }
    }

    /// Whether any run work is pending or in flight.
    #[cfg_attr(not(any(feature = "test-util", lithia_loom, test)), allow(dead_code))]
    pub(crate) fn busy(&self) -> bool {
        self.run.is_some() || self.queued || !self.handover.is_empty() || self.releasing
    }

    /// No run work pending or in flight, no first run still to seed, and no entry open.
    #[cfg_attr(not(any(feature = "test-util", lithia_loom, test)), allow(dead_code))]
    pub(crate) fn is_quiet(&self) -> bool {
        !(self.busy() || self.unseeded || !self.entries.is_empty())
    }

    /// Closes the node to new children, releasing its generation into `out`; returns what it let go of and the
    /// children linked so far.
    pub(crate) fn close(&mut self, out: &mut Vec<NodeRef>) -> (LetGo, Vec<NodeRef>) {
        self.closed = true;
        let linked: Vec<NodeRef> = self.subscribers.live().into_vec();
        (self.release_all(out), linked)
    }

    /// Records a node created by this node's run in its generation, or, keyed, in its keyed set;
    /// returns the keyed nodes created before whose key hashes alike, to check for a duplicate.
    pub(crate) fn note_created(&mut self, node: &NodeRef, keyed: bool) -> Vec<NodeRef> {
        crate::testing::trace::note_created(&mut self.trace, node);
        if self.closed {
            return Vec::new();
        }
        if keyed {
            keyed::note_fresh(self, node)
        } else {
            self.generation.push(node.clone());
            Vec::new()
        }
    }
}
