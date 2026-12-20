// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's scheduling state and its lock: entries, the run slot, the epochs it owes (spec §7, §11.4).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::MutexGuard;

#[allow(unused_imports)]
use super::node::*;
use crate::Site;
use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::epoch::{Epoch, Epochs};
use crate::engine::graph::ids::{EpochId, NodeId, RunId, Stamp};
use crate::engine::graph::keyed::{self, KeyedSet};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::sets::{ParentMask, WriterSet};
use crate::engine::run::RunControl;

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
    /// What `lithia::test::settled` follows from this node; only `testing::trace` touches it.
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
        tests::CHECKS.with(|checks: &std::cell::Cell<usize>| checks.set(checks.get() + 1));
        if self.epoch.strong_count() == 0 {
            return None;
        }
        self.epoch.upgrade().filter(|epoch: &Arc<Epoch>| !epoch.has_settled())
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
                !entry.due.contains(Due::RUNNABLE) || entry.waiting.is_empty(),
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

    /// Whether this node, as `child`'s creator, may still replace it or keep it: an entry it has not
    /// decided, a run it will start or restart, or a run under way that has not reclaimed `child`.
    pub(crate) fn decides(&self, child: &Header) -> bool {
        let undecided_entry: bool = self.entries.values().any(|entry: &Entry| !entry.due.contains(Due::RUNNABLE));
        let next_run: bool = self.run.is_none()
            && (self.queued
                || !self.handover.is_empty()
                || self.entries.values().any(|entry: &Entry| entry.due.contains(Due::RUNNABLE)));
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

    /// The unreleased record a run, or the handover to the next run, holds for `epoch`.
    pub(crate) fn owed_mut(&mut self, epoch: EpochId) -> Option<&mut Served> {
        if let Some(slot) = self.run.as_mut()
            && let Some(served) = slot.served.iter_mut().find(|s: &&mut Served| s.epoch.id == epoch && !s.released)
        {
            return Some(served);
        }
        self.handover.iter_mut().find(|s: &&mut Served| s.epoch.id == epoch && !s.released)
    }

    /// The live subscribers in id order, the order ties break in (spec §7.5), pruning freed ones;
    /// the caller drops them after unlocking.
    pub(crate) fn children(&mut self) -> Children {
        self.subscribers.live()
    }

    /// The live subscribers reading any of `changed`, as `children` gathers them (spec §7.6).
    pub(crate) fn children_reading(&mut self, changed: SubNodeSet) -> Children {
        if changed == SubNodeSet::ALL { self.subscribers.live() } else { self.subscribers.reading(changed) }
    }

    /// Whether any run work is pending or in flight.
    pub(crate) fn busy(&self) -> bool {
        self.run.is_some() || self.queued || !self.handover.is_empty() || self.releasing
    }

    /// No run work pending or in flight, no first run still to seed, and no entry open.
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

    /// Whether any node subscribes to this one.
    pub(crate) fn has_subscribers(&self) -> bool {
        !self.subscribers.is_empty()
    }

    /// The entry for `epoch`, framed, opened with one of its tokens if there is none; with the children
    /// to frame in it unless an entry or a run owing the epoch counted them already (spec §7.2).
    pub(crate) fn open_entry(&mut self, epoch: &Arc<Epoch>) -> (&mut Entry, Option<Children>) {
        let opened: bool = !self.entries.contains_key(&epoch.id);
        if opened {
            epoch.open_token();
        }
        // An entry an uncounted release opened, and a run owing the epoch through one, counted no
        // child: framing marks them framed and goes on below (spec §7.2, Framing).
        let upgrade: bool = self.entries.get(&epoch.id).is_none_or(|entry: &Entry| !entry.framed);
        let framed: Option<Children> = if upgrade {
            let counted: Option<bool> = self.owed_mut(epoch.id).map(|record: &mut Served| {
                let was: bool = record.framed;
                record.framed = true;
                was
            });
            (counted != Some(true)).then(|| self.children())
        } else {
            None
        };
        let entry: &mut Entry = self.entries.get_or_insert_with(epoch.id, || Entry::new(epoch.clone()));
        if upgrade && !opened {
            // Decided again once its children are framed, so no run releases them before.
            entry.due.remove(Due::RUNNABLE);
        }
        entry.framed = true;
        (entry, framed)
    }

    /// The entry for `epoch`, opened by an uncounted release with one of its tokens if there is none;
    /// framed only if a run owing the epoch counted its children (spec §7.2, Releasing).
    pub(crate) fn open_unframed(&mut self, epoch: &Arc<Epoch>) -> &mut Entry {
        if !self.entries.contains_key(&epoch.id) {
            epoch.open_token();
            let framed: bool = self.owed_mut(epoch.id).is_some_and(|record: &mut Served| record.framed);
            let mut entry: Entry = Entry::new(epoch.clone());
            entry.framed = framed;
            return self.entries.get_or_insert_with(epoch.id, || entry);
        }
        self.entries.get_or_insert_with(epoch.id, || Entry::new(epoch.clone()))
    }

    /// Whether a run in flight, or the handover a superseded one left, still owes any epoch.
    pub(crate) fn owes_any(&self) -> bool {
        let owed: &ServedList = match self.run.as_ref() {
            Some(slot) => &slot.served,
            None => &self.handover,
        };
        owed.iter().any(|served: &Served| !served.released)
    }

    /// No run in flight and an entry ready to run: a run that is owed already.
    pub(crate) fn owes_a_run(&self) -> bool {
        self.run.is_none() && self.entries.values().any(Entry::is_ready)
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

/// A node's open entries in ascending epoch order; most nodes hold none or one at a time.
#[derive(Default)]
pub(crate) struct Entries(Vec<(EpochId, Entry)>);

impl Entries {
    fn position(&self, epoch: EpochId) -> Result<usize, usize> {
        self.0.binary_search_by_key(&epoch, |(id, _): &(EpochId, Entry)| *id)
    }

    pub(crate) fn get(&self, epoch: &EpochId) -> Option<&Entry> {
        self.position(*epoch).ok().map(|at: usize| &self.0[at].1)
    }

    pub(crate) fn get_mut(&mut self, epoch: &EpochId) -> Option<&mut Entry> {
        self.position(*epoch).ok().map(|at: usize| &mut self.0[at].1)
    }

    pub(crate) fn contains_key(&self, epoch: &EpochId) -> bool {
        self.position(*epoch).is_ok()
    }

    /// The entry for `epoch`, made by `make` if there is none.
    pub(crate) fn get_or_insert_with(&mut self, epoch: EpochId, make: impl FnOnce() -> Entry) -> &mut Entry {
        let at: usize = match self.position(epoch) {
            Ok(at) => at,
            Err(at) => {
                // One entry at first, as most nodes hold: a backlog still doubles it, but a node that ran once
                // keeps one entry's buffer for life, not the four `Vec` starts with.
                if self.0.capacity() == 0 {
                    self.0.reserve_exact(1);
                }
                self.0.insert(at, (epoch, make()));
                at
            }
        };
        &mut self.0[at].1
    }

    pub(crate) fn remove(&mut self, epoch: &EpochId) -> Option<Entry> {
        let at: usize = self.position(*epoch).ok()?;
        let (_, entry): (EpochId, Entry) = self.0.remove(at);
        self.shrink();
        Some(entry)
    }

    /// Removes, in epoch order, every entry `accept` takes, handing each to `take`.
    pub(crate) fn take_where(&mut self, mut accept: impl FnMut(&Entry) -> bool, mut take: impl FnMut(Entry)) {
        for (_, entry) in self.0.extract_if(.., |(_, entry): &mut (EpochId, Entry)| accept(entry)) {
            take(entry);
        }
        self.shrink();
    }

    /// Lets go of a buffer an epoch backlog grew, once it is empty again.
    fn shrink(&mut self) {
        if self.0.is_empty() && self.0.capacity() > 8 {
            self.0 = Vec::new();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&EpochId, &Entry)> {
        self.0.iter().map(|(id, entry): &(EpochId, Entry)| (id, entry))
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &EpochId> {
        self.0.iter().map(|(id, _): &(EpochId, Entry)| id)
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Entry> {
        self.0.iter().map(|(_, entry): &(EpochId, Entry)| entry)
    }
}

impl IntoIterator for Entries {
    type Item = (EpochId, Entry);
    type IntoIter = std::vec::IntoIter<(EpochId, Entry)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// What a node tracks for one epoch it is framed in (spec §7.2).
pub(crate) struct Entry {
    pub(crate) epoch: Arc<Epoch>,
    /// Parents not yet released.
    pub(crate) waiting: ParentMask,
    /// Writers on the chains that reached this entry.
    pub(crate) writers: WriterSet,
    /// Newest change stamp a release carried, or none.
    pub(crate) newest: Stamp,
    /// Change stamp to hand on to the children when this entry settles.
    pub(crate) carry: Stamp,
    /// What makes the node due in this epoch besides a newer change, and whether it is runnable.
    pub(crate) due: Due,
    /// The written node at the head of the chain, for cut diagnostics.
    pub(crate) origin: Option<&'static Site>,
    /// Its children were counted for its release: framing, a seed or a link opened it.
    pub(crate) framed: bool,
}

bitflags::bitflags! {
    /// Why an entry's node runs in its epoch besides a newer change, and how far deciding it got.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Due: u8 {
        /// The node's first run is due in this epoch.
        const FIRST = 1;
        /// A `lithia::reflow` is due in this epoch.
        const REFLOW = 1 << 1;
        /// Run whatever the versions say (recovery from failed parents, ghost parent).
        const FORCE = 1 << 2;
        /// The writer check refused the node in this epoch.
        const CUT = 1 << 3;
        /// Ready to be taken by the next run start.
        const RUNNABLE = 1 << 4;
        /// Held by the seed that opened it until that seed has framed its children (spec §7.2, Framing).
        const FRAMING = 1 << 5;
    }
}

impl Entry {
    pub(crate) fn new(epoch: Arc<Epoch>) -> Entry {
        Entry {
            epoch,
            waiting: ParentMask::new(),
            writers: WriterSet::new(),
            newest: Stamp::NONE,
            carry: Stamp::NONE,
            due: Due::empty(),
            origin: None,
            framed: true,
        }
    }

    /// Waiting on no parent and on no seed's framing, and not decided yet: `decide` may take it.
    pub(crate) fn is_undecided(&self) -> bool {
        self.waiting.is_empty() && !self.due.intersects(Due::RUNNABLE | Due::FRAMING)
    }

    /// Runnable and waiting on no parent: the next run start takes it.
    pub(crate) fn is_ready(&self) -> bool {
        self.due.contains(Due::RUNNABLE) && self.waiting.is_empty()
    }

    /// Due only for a reflow: no first run, no forced rerun, no change newer than `ran_at`.
    pub(crate) fn reflow_only(&self, ran_at: Stamp) -> bool {
        self.due.intersection(Due::FIRST | Due::REFLOW | Due::FORCE) == Due::REFLOW && self.newest <= ran_at
    }
}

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
    /// It protected a superseded run and has produced no item yet: new input waits for its first
    /// item instead of superseding it, so a node always makes progress (spec §7.3 item 4).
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

/// A node's subscribers by id, held weakly and kept in id order in one list, which a release walks
/// densely. A removal marks its entry; marks are dropped at once when they reach half the list.
pub(crate) struct Subscribers {
    /// In id order; `None` marks a removed subscriber.
    list: smallvec::SmallVec<[(NodeId, Option<Subscriber>); 2]>,
    /// How many entries are marked removed.
    removed: usize,
}

/// A subscriber, and the sub-nodes it reads of this node: every one unless it reads only some (spec §7.6).
pub(crate) struct Subscriber {
    pub(crate) child: WeakNodeRef,
    pub(crate) reads: SubNodeSet,
}

impl Subscribers {
    pub(crate) const fn new() -> Subscribers {
        Subscribers { list: smallvec::SmallVec::new_const(), removed: 0 }
    }

    pub(crate) fn insert(&mut self, id: NodeId, child: WeakNodeRef, reads: SubNodeSet) {
        let child: Subscriber = Subscriber { child, reads };
        // Children are linked as they are created, so ids mostly arrive in order and go last.
        if self.list.last().is_none_or(|(last, _): &(NodeId, Option<Subscriber>)| *last < id) {
            self.list.push((id, Some(child)));
            return;
        }
        match self.list.binary_search_by_key(&id, |(known, _): &(NodeId, Option<Subscriber>)| *known) {
            Ok(at) => {
                if self.list[at].1.replace(child).is_none() {
                    self.removed -= 1;
                }
            }
            Err(at) => self.list.insert(at, (id, Some(child))),
        }
    }

    /// Removes `id`; true if it was there.
    pub(crate) fn remove(&mut self, id: NodeId) -> bool {
        let Ok(at) = self.list.binary_search_by_key(&id, |(known, _): &(NodeId, Option<Subscriber>)| *known) else {
            return false;
        };
        if self.list[at].1.take().is_none() {
            return false;
        }
        self.removed += 1;
        if self.removed * 2 >= self.list.len() {
            self.compact();
        }
        true
    }

    /// Drops the marked entries.
    fn compact(&mut self) {
        self.keep(|entry: &mut Option<Subscriber>| -> bool { entry.is_some() });
    }

    /// Keeps the entries `f` accepts, in order, in one pass over the list; `f` must drop every marked one.
    #[inline(always)]
    fn keep(&mut self, mut f: impl FnMut(&mut Option<Subscriber>) -> bool) {
        let entries: &mut [(NodeId, Option<Subscriber>)] = self.list.as_mut_slice();
        let mut kept: usize = 0;
        for at in 0..entries.len() {
            if f(&mut entries[at].1) {
                if kept != at {
                    entries.swap(kept, at);
                }
                kept += 1;
            }
        }
        self.list.truncate(kept);
        self.removed = 0;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.len() == self.removed
    }

    pub(crate) fn clear(&mut self) {
        *self = Subscribers::new();
    }

    /// How many subscribers are held: freed ones not yet pruned included, removed ones not.
    pub(crate) fn len(&self) -> usize {
        self.list.len() - self.removed
    }

    /// The live subscribers in id order; freed and removed ones are pruned in the same walk.
    pub(crate) fn live(&mut self) -> Children {
        // Sized once: a list of more than two children allocates once instead of doubling; one that
        // fits inline skips the reserve call.
        let mut out: Children = Children::new();
        let count: usize = self.len();
        if count > out.inline_size() {
            out.reserve_exact(count);
        }
        self.keep(|entry: &mut Option<Subscriber>| -> bool {
            match entry.as_ref().and_then(|subscriber: &Subscriber| subscriber.child.upgrade()) {
                Some(node) => {
                    out.push(node);
                    true
                }
                None => false,
            }
        });
        out
    }

    /// The live subscribers in id order that read any of `changed`, tested before they are upgraded;
    /// freed ones among them and removed ones are pruned (spec §7.6). Sized once from a count of the readers.
    pub(crate) fn reading(&mut self, changed: SubNodeSet) -> Children {
        let mut out: Children = Children::new();
        // Counting is a mask test per entry, cheaper than the doublings a wide fan-out would make.
        let count: usize = self
            .list
            .iter()
            .filter(|(_, entry): &&(NodeId, Option<Subscriber>)| {
                entry.as_ref().is_some_and(|subscriber: &Subscriber| !subscriber.reads.intersection(changed).is_empty())
            })
            .count();
        if count > out.inline_size() {
            out.reserve_exact(count);
        }
        self.keep(|entry: &mut Option<Subscriber>| -> bool {
            let Some(subscriber) = entry else {
                return false;
            };
            if subscriber.reads.intersection(changed).is_empty() {
                return true;
            }
            match subscriber.child.upgrade() {
                Some(node) => {
                    out.push(node);
                    true
                }
                None => false,
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::engine::graph::scope::Scope;

    std::thread_local! {
        /// Checks of a wave's epoch on this thread.
        pub(super) static CHECKS: Cell<usize> = const { Cell::new(0) };
    }

    fn checks() -> usize {
        CHECKS.with(Cell::get)
    }

    /// Lists the waves of `count` writes whose epochs stay under way until the caller closes them.
    fn written(sched: &mut Sched, scope: &Arc<Scope>, count: usize) -> Vec<Arc<Epoch>> {
        let epochs: Vec<Arc<Epoch>> = (0..count).map(|_: usize| Epoch::root(scope)).collect();
        for epoch in &epochs {
            sched.add_wave(Wave {
                epoch: Arc::downgrade(epoch),
                id: epoch.id,
                stamp: Stamp::NONE,
                sub_nodes: SubNodeSet::ALL,
                reframed: false,
            });
        }
        epochs
    }

    #[test]
    fn a_burst_of_unframed_writes_checks_each_wave_a_few_times() {
        const WRITES: usize = 2_000;
        let scope: Arc<Scope> = Scope::new();
        let mut sched: Sched = Sched::new(false);
        // No run has caught up: every epoch is under way.
        let before: usize = checks();
        let epochs: Vec<Arc<Epoch>> = written(&mut sched, &scope, WRITES);
        let spent: usize = checks() - before;
        assert!(spent <= 4 * WRITES, "{spent} checks for {WRITES} writes");
        assert_eq!(sched.waves.len(), WRITES, "a wave under way went");
        // A seed takes its epoch's wave, a link every other one; each once, and listed while under way.
        assert_eq!(sched.take_waves(Some(epochs[WRITES / 2].id)).len(), 1);
        assert_eq!(sched.take_waves(None).len(), WRITES - 1);
        assert!(sched.take_waves(None).is_empty());
        assert_eq!(sched.waves.len(), WRITES, "a wave taken went while under way");
        // Settled, they go at the next write.
        for epoch in &epochs {
            epoch.close_token();
        }
        let last: Vec<Arc<Epoch>> = written(&mut sched, &scope, 1);
        assert_eq!(sched.waves.len(), 1);
        last[0].close_token();
        assert!(scope.is_settled());
    }

    #[test]
    fn settled_waves_behind_one_under_way_go() {
        let scope: Arc<Scope> = Scope::new();
        let mut sched: Sched = Sched::new(false);
        let stuck: Vec<Arc<Epoch>> = written(&mut sched, &scope, 1);
        for _ in 0..1_000 {
            written(&mut sched, &scope, 1)[0].close_token();
        }
        assert!(sched.waves.len() <= 8, "{} waves listed", sched.waves.len());
        assert!(sched.waves[0].under_way().is_some_and(|epoch: Arc<Epoch>| Arc::ptr_eq(&epoch, &stuck[0])));
        stuck[0].close_token();
        assert!(scope.is_settled());
    }

    fn dangling() -> WeakNodeRef {
        let weak: std::sync::Weak<crate::engine::graph::node::Node<u32>> = std::sync::Weak::new();
        weak
    }

    /// The ids the list holds, removed ones not yet dropped included.
    fn ids(subscribers: &Subscribers) -> Vec<NodeId> {
        subscribers.list.iter().map(|(id, _): &(NodeId, Option<Subscriber>)| *id).collect()
    }

    #[test]
    fn subscribers_freed_in_any_order_leave_a_short_list() {
        const COUNT: usize = 1_000;
        let mut subscribers: Subscribers = Subscribers::new();
        let ids: Vec<NodeId> = (0..COUNT).map(|_: usize| crate::engine::graph::ids::next_node_id()).collect();
        for id in &ids {
            subscribers.insert(*id, dangling(), SubNodeSet::ALL);
        }
        // Every other one, from the end: marked, and compacted before marks outnumber the rest.
        for id in ids.iter().rev().step_by(2) {
            assert!(subscribers.remove(*id));
            assert!(subscribers.removed * 2 < subscribers.list.len().max(1));
        }
        assert!(!subscribers.remove(ids[COUNT - 1]), "removed twice");
        assert!(subscribers.list.len() <= COUNT, "{} entries", subscribers.list.len());
        // A removed id linked again takes its place back.
        subscribers.insert(ids[COUNT - 1], dangling(), SubNodeSet::ALL);
        assert!(subscribers.remove(ids[COUNT - 1]));
        assert!(!subscribers.is_empty());
        // Freed children are pruned as the live ones are taken.
        assert!(subscribers.live().is_empty());
        assert!(subscribers.is_empty() && subscribers.list.is_empty());
    }

    #[test]
    fn a_change_visits_only_the_subscribers_reading_it() {
        use crate::access::sub_nodes::SubNode;
        let mut subscribers: Subscribers = Subscribers::new();
        let [a, b, c, d]: [NodeId; 4] = std::array::from_fn(|_: usize| crate::engine::graph::ids::next_node_id());
        subscribers.insert(a, dangling(), SubNode::value(0).into());
        subscribers.insert(b, dangling(), SubNode::value(1).into());
        subscribers.insert(c, dangling(), SubNodeSet::ALL);
        subscribers.insert(d, dangling(), SubNode::value(1).into());
        assert!(subscribers.remove(d) && ids(&subscribers).contains(&d), "marked, not yet dropped");
        // Visiting prunes a freed subscriber; one reading only unchanged sub-nodes is not visited, so it stays;
        // a removed one goes in the same walk.
        assert!(subscribers.reading(SubNode::value(0).into()).is_empty());
        assert_eq!(ids(&subscribers), vec![b]);
        assert!(!subscribers.is_empty());
        assert!(subscribers.live().is_empty() && subscribers.is_empty());
    }

    #[test]
    fn subscribers_stay_in_id_order() {
        let mut subscribers: Subscribers = Subscribers::new();
        let (a, b, c): (NodeId, NodeId, NodeId) = (
            crate::engine::graph::ids::next_node_id(),
            crate::engine::graph::ids::next_node_id(),
            crate::engine::graph::ids::next_node_id(),
        );
        for id in [c, a, b] {
            subscribers.insert(id, dangling(), SubNodeSet::ALL);
        }
        assert_eq!(ids(&subscribers), vec![a, b, c]);
        assert!(subscribers.remove(b) && !subscribers.remove(b));
        assert!(subscribers.remove(a) && subscribers.remove(c) && subscribers.is_empty());
    }

    fn here() -> &'static str {
        "tests"
    }

    static HELD: crate::api::site::SiteCounter = crate::api::site::SiteCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

    /// A source node, which needs no runtime.
    fn source() -> crate::api::handle::SourceNode<u32> {
        use crate::api::options::{Implicit, Options, Shape};
        crate::expand::create::source(&SITE, 0, Options::new(Shape::new()), |_: Implicit<u32>| None)
    }

    #[test]
    fn readers_of_a_change_are_gathered_into_a_list_sized_once() {
        use crate::api::handle::Readable;
        const MOST: usize = 64;
        let nodes: Vec<crate::api::handle::SourceNode<u32>> = (0..MOST).map(|_: usize| source()).collect();
        let mut subscribers: Subscribers = Subscribers::new();
        for (at, node) in nodes.iter().enumerate() {
            let reads: SubNodeSet = if at % 3 == 0 { SubNodeSet::ALL } else { SubNodeSet::STATE_AND_ERROR };
            subscribers.insert(
                crate::engine::graph::ids::next_node_id(),
                Arc::downgrade(&node.__lithia_node().0),
                reads,
            );
        }
        // A third read values, 22 of 64: exactly that many, never a doubled guess of 32.
        let readers: Children = subscribers.reading(SubNodeSet::VALUES);
        assert_eq!((readers.len(), readers.capacity()), (22, 22));
    }

    #[test]
    fn live_children_are_gathered_into_a_list_sized_once() {
        use crate::api::handle::Readable;
        const MOST: usize = 64;
        let nodes: Vec<crate::api::handle::SourceNode<u32>> = (0..MOST).map(|_: usize| source()).collect();
        for count in [1, 2, 3, MOST / 2, MOST] {
            let mut subscribers: Subscribers = Subscribers::new();
            for node in &nodes[..count] {
                let strong: NodeRef = node.__lithia_node().0;
                subscribers.insert(crate::engine::graph::ids::next_node_id(), Arc::downgrade(&strong), SubNodeSet::ALL);
            }
            let live: Children = subscribers.live();
            assert_eq!(live.len(), count);
            // Inline up to two; past that, exactly the count, never a doubled guess.
            assert_eq!(live.capacity(), count.max(2), "{count} children");
        }
        // Removed subscribers still listed are not counted: 8 linked, 3 removed, 5 gathered into 5.
        let mut subscribers: Subscribers = Subscribers::new();
        let linked: Vec<NodeId> = (0..8).map(|_: usize| crate::engine::graph::ids::next_node_id()).collect();
        for (id, node) in linked.iter().zip(&nodes) {
            subscribers.insert(*id, Arc::downgrade(&node.__lithia_node().0), SubNodeSet::ALL);
        }
        assert!(linked[..3].iter().all(|id: &NodeId| subscribers.remove(*id)));
        assert_eq!((subscribers.list.len(), subscribers.len()), (8, 5));
        let live: Children = subscribers.live();
        assert_eq!((live.len(), live.capacity()), (5, 5));
    }

    fn control() -> Arc<RunControl> {
        let node: WeakNodeRef = dangling();
        Arc::new(RunControl::new(node, None, Scope::new(), RunId::NONE))
    }

    fn slot(served: ServedList, restart: bool) -> RunSlot {
        RunSlot { id: RunId::NONE, shared: control(), served, restart, protected: false }
    }

    /// An obligation to `epoch`, unreleased unless `released`.
    fn owed(epoch: &Arc<Epoch>, released: bool) -> Served {
        Served {
            epoch: epoch.clone(),
            writers: WriterSet::new(),
            tokens: 1,
            released,
            carry: Stamp::NONE,
            framed: false,
        }
    }

    fn list(records: Vec<Served>) -> ServedList {
        records.into_iter().collect()
    }

    /// An entry for a new epoch of `scope`, due as `due`.
    fn entry(scope: &Arc<Scope>, due: Due, framed: bool) -> (Arc<Epoch>, Entry) {
        let epoch: Arc<Epoch> = Epoch::root(scope);
        let mut entry: Entry = Entry::new(epoch.clone());
        entry.due = due;
        entry.framed = framed;
        (epoch, entry)
    }

    #[test]
    fn a_creator_decides_a_child_while_an_entry_is_undecided_or_a_run_is_coming() {
        let scope: Arc<Scope> = Scope::new();
        let child: crate::api::handle::SourceNode<u32> = source();
        let header: &Header = child.node.header();
        let sched = |setup: &dyn Fn(&mut Sched)| -> Sched {
            let mut sched: Sched = Sched::new(false);
            setup(&mut sched);
            sched
        };
        let put = |sched: &mut Sched, due: Due| {
            let (epoch, entry): (Arc<Epoch>, Entry) = entry(&scope, due, true);
            sched.entries.get_or_insert_with(epoch.id, || entry);
        };
        assert!(!sched(&|_: &mut Sched| {}).decides(header), "nothing in flight");
        assert!(sched(&|s: &mut Sched| put(s, Due::FIRST)).decides(header), "an entry not decided");
        assert!(sched(&|s: &mut Sched| put(s, Due::RUNNABLE)).decides(header), "a run to start for a ready entry");
        let mut running: Sched = sched(&|s: &mut Sched| put(s, Due::RUNNABLE));
        running.run = Some(slot(ServedList::new(), false));
        assert!(!running.decides(header), "a run in flight takes the ready entry");
        running.run = Some(slot(ServedList::new(), true));
        assert!(running.decides(header), "a run to restart");
        assert!(sched(&|s: &mut Sched| s.queued = true).decides(header), "a run spawned");
        let epoch: Arc<Epoch> = Epoch::root(&scope);
        assert!(
            sched(&|s: &mut Sched| s.handover.push(owed(&epoch, false))).decides(header),
            "a run to take over a handover"
        );
        let mut queued_behind_run: Sched = sched(&|s: &mut Sched| s.queued = true);
        queued_behind_run.run = Some(slot(ServedList::new(), false));
        assert!(!queued_behind_run.decides(header), "a queued run beside one in flight decides nothing new");
        header.keyed.undecided.store(true, Ordering::SeqCst);
        assert!(sched(&|_: &mut Sched| {}).decides(header), "the child is undecided by its keyed release");
        header.keyed.undecided.store(false, Ordering::SeqCst);
    }

    #[test]
    fn a_generation_released_takes_its_creation_edges_back_and_tells_a_trial() {
        let member: crate::api::handle::SourceNode<u32> = source();
        let m: NodeRef = member.node.erased();
        let header: &Header = m.header();
        let before: (u32, u64, bool) = (
            header.lifetime.flags.load(Ordering::SeqCst),
            header.lifetime.edges.load(Ordering::SeqCst),
            header.keyed.undecided.load(Ordering::SeqCst),
        );
        header.lifetime.flags.store(crate::engine::lifetime::support::flags::BY_CREATOR, Ordering::SeqCst);
        header.lifetime.edges.store(1, Ordering::SeqCst);
        let trial: Arc<crate::engine::lifetime::support::trial::Trial> =
            crate::engine::lifetime::support::trial::Trial::fresh();
        let mut sched: Sched = Sched::new(false);
        sched.claim = Some(trial.clone());
        let mut out: Vec<NodeRef> = Vec::new();
        // No generation, no keyed nodes: nothing to take, nobody told.
        let let_go: LetGo = sched.take_generation(&mut out);
        assert!(out.is_empty() && let_go.of(&out).is_empty() && !trial.is_dirty());
        sched.generation.push(m.clone());
        let let_go: LetGo = sched.take_generation(&mut out);
        assert_eq!(let_go.of(&out).len(), 1, "the unkeyed member is let go of");
        crate::engine::lifetime::support::edges::creations_lost(&out, let_go);
        assert!(sched.generation.is_empty());
        assert_eq!(header.lifetime.edges.load(Ordering::SeqCst), 0, "its creation edge is taken back");
        assert_eq!(header.lifetime.flags.load(Ordering::SeqCst), crate::engine::lifetime::support::flags::LOST_CREATOR);
        assert!(header.keyed.undecided.load(Ordering::SeqCst), "undecided until the release lands");
        assert!(trial.is_dirty(), "a trial that claimed the creator is told it lost creations");
        header.lifetime.flags.store(before.0, Ordering::SeqCst);
        header.lifetime.edges.store(before.1, Ordering::SeqCst);
        header.keyed.undecided.store(before.2, Ordering::SeqCst);
    }

    #[test]
    fn losing_creations_tells_the_trial_that_claimed_the_node_and_no_other() {
        let mut sched: Sched = Sched::new(false);
        sched.lose_creations();
        let trial: Arc<crate::engine::lifetime::support::trial::Trial> =
            crate::engine::lifetime::support::trial::Trial::fresh();
        sched.claim = Some(trial.clone());
        assert!(!trial.is_dirty());
        sched.lose_creations();
        assert!(trial.is_dirty());
    }

    #[test]
    fn the_unreleased_record_for_an_epoch_is_a_runs_or_the_handovers() {
        let scope: Arc<Scope> = Scope::new();
        let (e1, e2, e3): (Arc<Epoch>, Arc<Epoch>, Arc<Epoch>) =
            (Epoch::root(&scope), Epoch::root(&scope), Epoch::root(&scope));
        let mut sched: Sched = Sched::new(false);
        sched.handover = list(vec![owed(&e1, false), owed(&e3, true)]);
        assert_eq!(sched.owed_mut(e1.id).map(|record: &mut Served| record.epoch.id), Some(e1.id), "the handover's");
        assert!(sched.owed_mut(e2.id).is_none());
        assert!(sched.owed_mut(e3.id).is_none(), "a released one is owed no more");
        sched.handover = ServedList::new();
        sched.run = Some(slot(list(vec![owed(&e1, true), owed(&e2, false), owed(&e3, false)]), false));
        assert!(sched.owed_mut(e1.id).is_none(), "released");
        assert_eq!(sched.owed_mut(e2.id).map(|record: &mut Served| record.epoch.id), Some(e2.id));
        assert_eq!(sched.owed_mut(e3.id).map(|record: &mut Served| record.epoch.id), Some(e3.id));
        // A run that owes nothing for the epoch leaves it to the handover, which a run in flight does not have;
        // the record found is the one for that epoch, not the first unreleased.
        let owes: Option<bool> =
            sched.owed_mut(e2.id).map(|record: &mut Served| std::mem::replace(&mut record.framed, true));
        assert_eq!(owes, Some(false));
        assert!(sched.run.as_ref().is_some_and(|run: &RunSlot| run.served[1].framed && !run.served[2].framed));
        assert!(sched.owes_any());
        sched.run = Some(slot(list(vec![owed(&e1, true)]), false));
        assert!(!sched.owes_any(), "a run owing nothing unreleased");
        sched.run = None;
        assert!(!sched.owes_any());
        sched.handover = list(vec![owed(&e2, true), owed(&e3, false)]);
        assert!(sched.owes_any(), "the handover's, with no run");
        sched.run = Some(slot(ServedList::new(), false));
        assert!(!sched.owes_any(), "the run's list is the one that counts while it is in flight");
    }

    #[test]
    fn children_reading_a_change_are_those_that_read_a_sub_node_it_changed() {
        use crate::access::sub_nodes::SubNode;
        let nodes: Vec<crate::api::handle::SourceNode<u32>> = (0..3).map(|_: usize| source()).collect();
        let mut sched: Sched = Sched::new(false);
        let reads: [SubNodeSet; 3] = [SubNode::value(0).into(), SubNode::value(1).into(), SubNodeSet::ALL];
        let ids: Vec<NodeId> =
            nodes.iter().map(|node: &crate::api::handle::SourceNode<u32>| node.node.header().id).collect();
        for ((node, id), reads) in nodes.iter().zip(&ids).zip(reads) {
            sched.subscribers.insert(*id, Arc::downgrade(&node.node.erased()), reads);
        }
        let of =
            |children: Children| -> Vec<NodeId> { children.iter().map(|child: &NodeRef| child.header().id).collect() };
        assert_eq!(of(sched.children_reading(SubNodeSet::ALL)), ids);
        assert_eq!(of(sched.children_reading(SubNode::value(0).into())), vec![ids[0], ids[2]]);
        assert_eq!(of(sched.children_reading(SubNode::value(1).into())), vec![ids[1], ids[2]]);
        assert_eq!(of(sched.children()), ids);
    }

    #[test]
    fn a_node_is_busy_while_a_run_is_in_flight_queued_handed_over_or_releasing() {
        let scope: Arc<Scope> = Scope::new();
        let epoch: Arc<Epoch> = Epoch::root(&scope);
        let (ep, entry): (Arc<Epoch>, Entry) = entry(&scope, Due::empty(), true);
        type Setup = fn(&mut Sched, &Arc<Epoch>);
        let cases: [(&str, Setup, bool, bool); 8] = [
            ("idle", |_: &mut Sched, _: &Arc<Epoch>| {}, false, false),
            ("run", |s: &mut Sched, _: &Arc<Epoch>| s.run = Some(slot(ServedList::new(), false)), true, true),
            ("queued", |s: &mut Sched, _: &Arc<Epoch>| s.queued = true, true, true),
            ("handover", |s: &mut Sched, e: &Arc<Epoch>| s.handover.push(owed(e, false)), true, true),
            ("releasing", |s: &mut Sched, _: &Arc<Epoch>| s.releasing = true, true, true),
            ("unseeded", |s: &mut Sched, _: &Arc<Epoch>| s.unseeded = true, false, true),
            ("closed", |s: &mut Sched, _: &Arc<Epoch>| s.closed = true, false, false),
            (
                "both",
                |s: &mut Sched, _: &Arc<Epoch>| {
                    s.queued = true;
                    s.releasing = true
                },
                true,
                true,
            ),
        ];
        for (name, setup, busy, not_quiet) in cases {
            let mut sched: Sched = Sched::new(false);
            setup(&mut sched, &epoch);
            assert_eq!((sched.busy(), !sched.is_quiet()), (busy, not_quiet), "{name}");
        }
        let mut sched: Sched = Sched::new(false);
        assert!(sched.is_quiet());
        sched.entries.get_or_insert_with(ep.id, || entry);
        assert!(!sched.busy() && !sched.is_quiet(), "an open entry is no run work, but not quiet");
    }

    #[test]
    fn opening_an_entry_frames_it_and_decides_an_upgraded_one_again() {
        let scope: Arc<Scope> = Scope::new();
        let mut sched: Sched = Sched::new(false);
        // An entry an uncounted release opened and a run decided: framing it takes its ready mark back.
        let (unframed, entry_unframed): (Arc<Epoch>, Entry) = entry(&scope, Due::RUNNABLE, false);
        sched.entries.get_or_insert_with(unframed.id, || entry_unframed);
        let (opened_entry, children): (&mut Entry, Option<Children>) = sched.open_entry(&unframed);
        assert!(opened_entry.framed && !opened_entry.due.contains(Due::RUNNABLE));
        assert!(children.is_some(), "its children were not counted");
        // An entry already framed keeps what it was decided.
        let (framed, entry_framed): (Arc<Epoch>, Entry) = entry(&scope, Due::RUNNABLE, true);
        sched.entries.get_or_insert_with(framed.id, || entry_framed);
        let (kept, children): (&mut Entry, Option<Children>) = sched.open_entry(&framed);
        assert!(kept.framed && kept.due.contains(Due::RUNNABLE));
        assert!(children.is_none());
        // A new entry is opened framed, counted for its children, with no ready mark.
        let fresh: Arc<Epoch> = Epoch::root(&scope);
        let (opened, children): (&mut Entry, Option<Children>) = sched.open_entry(&fresh);
        assert!(opened.framed && !opened.due.contains(Due::RUNNABLE));
        assert!(children.is_some());
        // A run owing the epoch that counted its children leaves none to count.
        let counted: Arc<Epoch> = Epoch::root(&scope);
        let mut record: Served = owed(&counted, false);
        record.framed = true;
        sched.run = Some(slot(list(vec![record]), false));
        let (_, children): (&mut Entry, Option<Children>) = sched.open_entry(&counted);
        assert!(children.is_none());
    }

    #[test]
    fn entries_are_found_changed_and_removed_by_their_epoch() {
        let scope: Arc<Scope> = Scope::new();
        let mut entries: Entries = Entries::default();
        let (a, entry_a): (Arc<Epoch>, Entry) = entry(&scope, Due::FIRST, true);
        let (b, entry_b): (Arc<Epoch>, Entry) = entry(&scope, Due::REFLOW, true);
        let c: Arc<Epoch> = Epoch::root(&scope);
        entries.get_or_insert_with(b.id, || entry_b);
        entries.get_or_insert_with(a.id, || entry_a);
        assert!(entries.contains_key(&a.id) && entries.contains_key(&b.id) && !entries.contains_key(&c.id));
        assert!(entries.get(&a.id).is_some_and(|found: &Entry| found.due == Due::FIRST));
        assert!(entries.get(&c.id).is_none());
        entries.get_mut(&b.id).expect("an entry").due = Due::FORCE;
        assert!(entries.get(&b.id).is_some_and(|found: &Entry| found.due == Due::FORCE));
        assert!(entries.get_mut(&c.id).is_none());
        assert_eq!(entries.keys().copied().collect::<Vec<EpochId>>(), vec![a.id, b.id], "in epoch order");
        assert!(entries.remove(&a.id).is_some() && entries.remove(&a.id).is_none());
        assert!(!entries.contains_key(&a.id) && !entries.is_empty());
    }

    #[test]
    fn an_entry_is_ready_when_runnable_and_waiting_on_no_parent() {
        let scope: Arc<Scope> = Scope::new();
        for (due, waits, ready) in [
            (Due::RUNNABLE, false, true),
            (Due::RUNNABLE, true, false),
            (Due::FIRST, false, false),
            (Due::empty(), true, false),
        ] {
            let (_, mut entry): (Arc<Epoch>, Entry) = entry(&scope, due, true);
            if waits {
                entry.waiting.add(0);
            }
            assert_eq!(entry.is_ready(), ready, "{due:?}, waiting {waits}");
        }
    }

    #[test]
    fn an_entry_due_only_for_a_reflow_has_no_newer_change() {
        let scope: Arc<Scope> = Scope::new();
        let (older, newer): (Stamp, Stamp) = (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        assert!(older < newer);
        let cases: [(Due, Stamp, Stamp, bool); 9] = [
            (Due::REFLOW, older, older, true),
            (Due::REFLOW, older, newer, true),
            (Due::REFLOW, newer, older, false),
            (Due::REFLOW | Due::RUNNABLE | Due::CUT, older, newer, true),
            (Due::REFLOW | Due::FIRST, older, newer, false),
            (Due::REFLOW | Due::FORCE, older, newer, false),
            (Due::FIRST | Due::FORCE, older, newer, false),
            (Due::RUNNABLE, older, newer, false),
            (Due::empty(), older, newer, false),
        ];
        // Whether a change at `newest` is newer than what the run that started at `ran_at` saw.
        for (due, newest, ran_at, only) in cases {
            let (_, mut entry): (Arc<Epoch>, Entry) = entry(&scope, due, true);
            entry.newest = newest;
            assert_eq!(entry.reflow_only(ran_at), only, "{due:?} newest {newest:?} ran {ran_at:?}");
        }
    }

    #[test]
    fn records_for_one_epoch_merge_into_one() {
        let scope: Arc<Scope> = Scope::new();
        let (e1, e2): (Arc<Epoch>, Arc<Epoch>) = (Epoch::root(&scope), Epoch::root(&scope));
        let (low, high): (Stamp, Stamp) = (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        let writer = |n: u64| -> WriterSet {
            let mut set: WriterSet = WriterSet::new();
            set.insert(crate::engine::graph::ids::WriterId::lineage(n));
            set
        };
        let record = |epoch: &Arc<Epoch>, tokens: u32, released: bool, carry: Stamp, framed: bool, n: u64| -> Served {
            Served { epoch: epoch.clone(), writers: writer(n), tokens, released, carry, framed }
        };
        let mut served: ServedList = ServedList::new();
        merge_served(&mut served, record(&e1, 1, true, low, false, 1));
        merge_served(&mut served, record(&e2, 5, false, low, true, 2));
        assert_eq!(served.len(), 2, "one record per epoch");
        merge_served(&mut served, record(&e1, 2, true, high, true, 3));
        assert_eq!(served.len(), 2);
        let merged: &Served = &served[0];
        assert_eq!((merged.tokens, merged.released, merged.carry, merged.framed), (3, true, high, true));
        assert!(merged.writers.contains(crate::engine::graph::ids::WriterId::lineage(1)));
        assert!(merged.writers.contains(crate::engine::graph::ids::WriterId::lineage(3)));
        assert!(!merged.writers.contains(crate::engine::graph::ids::WriterId::lineage(2)), "another epoch's writers");
        // Released only if both were; framed if either was.
        merge_served(&mut served, record(&e1, 1, false, Stamp::NONE, false, 4));
        let merged: &Served = &served[0];
        assert_eq!((merged.tokens, merged.released, merged.carry, merged.framed), (4, false, high, true));
        assert_eq!((served[1].tokens, served[1].released, served[1].framed), (5, false, true));
        merge_served(&mut served, record(&e2, 1, true, low, false, 5));
        assert_eq!((served[1].tokens, served[1].released, served[1].framed), (6, false, true));
    }

    #[test]
    fn a_subscriber_linked_again_replaces_its_entry_and_takes_back_its_mark() {
        let mut subscribers: Subscribers = Subscribers::new();
        let [a, b, c]: [NodeId; 3] = std::array::from_fn(|_: usize| crate::engine::graph::ids::next_node_id());
        for id in [a, b, c] {
            subscribers.insert(id, dangling(), SubNodeSet::ALL);
        }
        // The last id again is the same subscriber, not a second one.
        subscribers.insert(c, dangling(), SubNodeSet::ALL);
        assert_eq!((ids(&subscribers), subscribers.len()), (vec![a, b, c], 3));
        // One marked removed, linked again: no longer removed.
        assert!(subscribers.remove(a));
        assert_eq!((subscribers.list.len(), subscribers.len()), (3, 2));
        subscribers.insert(a, dangling(), SubNodeSet::ALL);
        assert_eq!((subscribers.list.len(), subscribers.len(), subscribers.removed), (3, 3, 0));
        // An id that sorts between two is placed there.
        let mut sparse: Subscribers = Subscribers::new();
        sparse.insert(a, dangling(), SubNodeSet::ALL);
        sparse.insert(c, dangling(), SubNodeSet::ALL);
        sparse.insert(b, dangling(), SubNodeSet::ALL);
        assert_eq!(ids(&sparse), vec![a, b, c]);
    }

    #[test]
    fn entries_know_whether_they_are_empty_and_list_what_they_hold() {
        let scope: Arc<Scope> = Scope::new();
        let mut entries: Entries = Entries::default();
        assert!(entries.is_empty() && entries.iter().next().is_none() && entries.keys().next().is_none());
        let made: Vec<(Arc<Epoch>, Entry)> = (0..3).map(|_: usize| entry(&scope, Due::FIRST, true)).collect();
        let epochs: Vec<EpochId> = made.iter().map(|(epoch, _): &(Arc<Epoch>, Entry)| epoch.id).collect();
        for (epoch, entry) in made {
            entries.get_or_insert_with(epoch.id, || entry);
        }
        assert!(!entries.is_empty());
        assert_eq!(entries.iter().map(|(id, _): (&EpochId, &Entry)| *id).collect::<Vec<EpochId>>(), epochs);
        assert_eq!(entries.keys().copied().collect::<Vec<EpochId>>(), epochs);
        assert_eq!(entries.values().count(), 3);
        // Taking removes what is accepted, in epoch order, and leaves the rest.
        let mut taken: Vec<EpochId> = Vec::new();
        entries.take_where(|entry: &Entry| entry.epoch.id != epochs[1], |entry: Entry| taken.push(entry.epoch.id));
        assert_eq!(taken, vec![epochs[0], epochs[2]]);
        assert_eq!(entries.keys().copied().collect::<Vec<EpochId>>(), vec![epochs[1]]);
        assert!(entries.remove(&epochs[1]).is_some());
        assert!(entries.is_empty());
    }

    #[test]
    fn a_run_is_owed_while_none_is_in_flight_and_an_entry_is_ready() {
        let scope: Arc<Scope> = Scope::new();
        let mut sched: Sched = Sched::new(false);
        assert!(!sched.owes_a_run(), "no entry");
        let (waiting, mut entry_waiting): (Arc<Epoch>, Entry) = entry(&scope, Due::RUNNABLE, true);
        entry_waiting.waiting.add(0);
        sched.entries.get_or_insert_with(waiting.id, || entry_waiting);
        assert!(!sched.owes_a_run(), "an entry waiting on a parent");
        let (ready, entry_ready): (Arc<Epoch>, Entry) = entry(&scope, Due::RUNNABLE, true);
        sched.entries.get_or_insert_with(ready.id, || entry_ready);
        assert!(sched.owes_a_run());
        sched.run = Some(slot(ServedList::new(), false));
        assert!(!sched.owes_a_run(), "the run in flight takes it");
    }
}
