// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node or an output shows: its phase, error, version, the stamps of its sub-nodes and the load it awaits, and
//! the streams that watch them (spec §3.4, §3.7, §5.3, §7.6).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Failure;
use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::ids::{AtomicBitsCell, RunId, Stamp};
use crate::engine::graph::load::{
    AwaitedLoads, AwaitedLoadsSlot, DroppedLoads, Load, LoadGave, LoadOwner, LoadStep, TaskTakenIn,
};
use crate::engine::graph::node::ChangeSender;
use crate::engine::graph::sub_nodes::SubNodeStamps;
use crate::engine::protocol::first_poll::HeldWindows;
use crate::engine::run::load::LoadTask;
use crate::engine::sync::{ArcCell, AtomicBool, AtomicU32, Mutex, MutexGuard};

/// Bits of a node's phase word; its `State` derives from it, and whether it holds an error (spec §5.3).
pub(crate) mod phase {
    /// The body that feeds the node is under way and has given it no item yet, or the node awaits a load.
    pub(crate) const PENDING: u32 = 1;
    /// The last run panicked, its load did, its parents failed the node, or its runtime shut down.
    pub(crate) const FAILED: u32 = 2;
    /// The node was disposed.
    pub(crate) const GHOST: u32 = 4;
    /// The node holds an error: its latest failure, until its next success (spec §3.4).
    pub(crate) const ERRORED: u32 = 8;
    /// Beside `PENDING`, and cleared with it: `Pending` is stabilized, as from the node's creation to its first item,
    /// and once a poll leaves a run suspended; until then it passes, and the node stabilizes nothing (spec §7.6).
    pub(crate) const STABILIZED_PENDING: u32 = 16;
    /// The node holds a load, whether or not it is `Pending`: one whose code emitted goes on beside a `Ready` node (spec
    /// §3.6).
    pub(crate) const HOLDS_LOAD: u32 = 32;
    /// An output's: nothing has given it a value yet, an `init` being none, so it is `Pending` unless it failed (spec
    /// §3.7 rule 5).
    pub(crate) const AWAITS_FIRST_VALUE: u32 = 64;
    /// Beside `FAILED`, and cleared with it: an output failed as its host-node did, and lost nothing by it, so it recovers
    /// as that does (spec §9.2).
    pub(crate) const FAILED_BY_HOST: u32 = 128;
    /// The node has failed since the last run of its body started, by that body or by its parents: the run is over, and
    /// nothing emitted for it lands any more, whether or not the node recovers since (spec §3.6).
    pub(crate) const LAST_RUN_FAILED: u32 = 256;
}

/// What a node shows its readers besides its value; every node has one, an output too.
pub(crate) struct VisibleState {
    /// The newest change of its own value or a part; `stamps` and a host-node's outputs keep each one's (spec §7.6).
    pub(crate) version: AtomicBitsCell<Stamp>,
    /// Its state and error stamps, what it stabilized, and the stamps of the parts a crate gives it (spec §7.6).
    pub(crate) stamps: Arc<SubNodeStamps>,
    /// Its latest failure, held until its next success, whatever its state; changed only under its lock, with
    /// the `ERRORED` bit (spec §3.4).
    pub(crate) error: ArcCell<Failure>,
    /// The loads the node holds; changed with the phase, whose `HOLDS_LOAD` says whether there is one, under their lock
    /// (spec §3.6).
    pub(crate) awaited: Mutex<AwaitedLoadsSlot>,
    /// The `changes()` channel, made by the first stream.
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    /// Its state, and whether it holds an error: bits of `phase`.
    pub(crate) phase: AtomicU32,
    /// Set once a change stream exists, so a change on a node without one takes no lock.
    pub(crate) streamed: AtomicBool,
}

impl VisibleState {
    /// What a new node shows: `pending` until its body gives it a value, with no error and no change yet.
    #[inline]
    pub(crate) fn new(pending: bool, stamps: Arc<SubNodeStamps>) -> VisibleState {
        VisibleState {
            version: AtomicBitsCell::new(Stamp::NONE),
            stamps,
            error: ArcCell::new(None),
            awaited: Mutex::new(None),
            changes: Mutex::new(None),
            phase: AtomicU32::new(if pending { phase::PENDING | phase::STABILIZED_PENDING } else { 0 }),
            streamed: AtomicBool::new(false),
        }
    }

    /// What a new output shows: `Pending` until something gives it a value (spec §3.7 rule 5).
    pub(crate) fn of_an_output() -> VisibleState {
        let visible: VisibleState = VisibleState::new(true, SubNodeStamps::new(0, true));
        visible.transition(phase::AWAITS_FIRST_VALUE, 0);
        visible
    }

    #[inline]
    pub(crate) fn phase(&self) -> u32 {
        self.phase.load(Ordering::SeqCst)
    }

    #[inline]
    pub(crate) fn is_ghost(&self) -> bool {
        self.phase() & phase::GHOST != 0
    }

    /// Sets `set` and clears `clear` in one step, so no reader sees a phase between the two.
    #[inline]
    pub(crate) fn transition(&self, set: u32, clear: u32) {
        let update = |bits: u32| Some((bits | set) & !clear);
        let _ = self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, update);
    }

    #[inline]
    pub(crate) fn clear_bits(&self, bits: u32) {
        self.phase.fetch_and(!bits, Ordering::SeqCst);
    }

    /// The node's error: its latest failure, until its next success, whatever its state (spec §3.4).
    pub(crate) fn error(&self) -> Option<Arc<Failure>> {
        if self.phase() & phase::ERRORED == 0 {
            return None;
        }
        // A success clearing it between the bit and the record leaves none, as the bit would say.
        self.error.load_full()
    }

    /// Enters `Pending` for a starting run and leaves `Failed` in one step; the error stays until the run
    /// succeeds (spec §3.4).
    #[inline]
    pub(crate) fn begin_run(&self) {
        self.transition(phase::PENDING, phase::FAILED | phase::LAST_RUN_FAILED);
    }

    /// A run of the node's body starts: `Pending` until the body gives it a value or ends (spec §3.4, §8).
    #[inline]
    pub(crate) fn body_begins(&self) {
        if self.phase() & (phase::PENDING | phase::HOLDS_LOAD) == 0 {
            // Nothing is awaited.
            self.begin_run();
            return;
        }
        // Beside a load that lands: one of an earlier run leaves the wait for this one (`load_gave`).
        let _awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        self.begin_run();
    }

    /// Awaits `load`, the node's latest write, `Pending` until it lands; the loads it drops (spec §3.6).
    pub(crate) fn await_load(&self, load: Arc<Load>, owner: LoadOwner) -> DroppedLoads {
        self.await_emitted_load(load, owner, || true).unwrap_or_default()
    }

    /// Awaits `load` as `await_load` does, for an emit that `still_lands`: see `emitted_value_is_there`.
    pub(crate) fn await_emitted_load(
        &self,
        load: Arc<Load>,
        owner: LoadOwner,
        still_lands: impl FnOnce() -> bool,
    ) -> Option<DroppedLoads> {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        still_lands().then(|| {
            self.transition(phase::PENDING | phase::HOLDS_LOAD, phase::FAILED | phase::FAILED_BY_HOST);
            AwaitedLoads::place(&mut awaited, load, owner)
        })
    }

    /// Awaits `load` as `await_load` does, handed over by the code of `by`. None, changing nothing, if that was dropped,
    /// which a failing parent or a run's end does without the node's write lock.
    pub(crate) fn await_load_beside(&self, by: &Arc<Load>, load: Arc<Load>) -> Option<DroppedLoads> {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        let dropped: DroppedLoads = AwaitedLoads::place_beside(&mut awaited, by, load)?;
        self.transition(phase::PENDING, phase::FAILED | phase::FAILED_BY_HOST);
        Some(dropped)
    }

    /// Whether the node awaits a load.
    #[inline]
    pub(crate) fn holds_a_load(&self) -> bool {
        self.phase() & phase::HOLDS_LOAD != 0
    }

    /// Whether what `load` gives lands: nothing that drops it was written since.
    pub(crate) fn awaits(&self, load: &Arc<Load>) -> bool {
        self.awaited.lock().as_deref().is_some_and(|awaited: &AwaitedLoads| awaited.is_under_way(load))
    }

    /// Whether what `load` gives lands, and the run `run` handed it over.
    pub(crate) fn awaits_of_run(&self, load: &Arc<Load>, run: RunId) -> bool {
        let owner: LoadOwner = LoadOwner::Run(run);
        self.awaited.lock().as_deref().is_some_and(|awaited: &AwaitedLoads| awaited.is_under_way_for(load, owner))
    }

    /// Has the loads the node awaits go on as those of `run`, whose end would drop an earlier run's.
    pub(crate) fn loads_go_on_for(&self, run: RunId) {
        if let Some(awaited) = self.awaited.lock().as_deref_mut() {
            awaited.go_on_for(run);
        }
    }

    /// Takes in the task of a load handed over, to start unless the load waits for another or was dropped. A task given
    /// back drops with the lock of the loads released, as it asks for them once more.
    pub(crate) fn takes_in(&self, task: Box<LoadTask>) -> TaskTakenIn {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        AwaitedLoads::takes_in(&mut awaited, task)
    }

    /// Holds `windows` as well while a first poll of what it awaits is due; given back where none is.
    pub(crate) fn hold(&self, windows: HeldWindows) -> HeldWindows {
        AwaitedLoads::hold(&mut self.awaited.lock(), windows)
    }

    /// Empties `awaited`, whose lock the caller holds; the loads it held.
    fn let_go(&self, awaited: &mut AwaitedLoadsSlot) -> DroppedLoads {
        self.clear_bits(phase::HOLDS_LOAD);
        DroppedLoads::of(awaited.take())
    }

    /// The node's latest write is a value that is there, equal to the one before or not: a success (spec §3.4). The
    /// loads it drops.
    #[inline]
    pub(crate) fn value_is_there(&self) -> DroppedLoads {
        self.emitted_value_is_there(|| true).unwrap_or_default()
    }

    /// `value_is_there` for an emit that `still_lands`; none, changing nothing, where it doesn't. A failure stops what
    /// emits first and then takes the lock this asks under, so an emit comes before it or not at all (spec §9.2).
    #[inline]
    pub(crate) fn emitted_value_is_there(&self, still_lands: impl FnOnce() -> bool) -> Option<DroppedLoads> {
        // One that is `Ready` and holds no load is written without the lock.
        if self.phase() & !phase::GHOST == 0 {
            return still_lands().then(DroppedLoads::default);
        }
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        still_lands().then(|| {
            self.succeed(phase::PENDING | phase::FAILED | phase::AWAITS_FIRST_VALUE);
            self.let_go(&mut awaited)
        })
    }

    /// `load` `gave` the node something, or ended with `failure`: a success but for that, which ends the wait unless a later
    /// write is to come, as `overtaken` says of its run. None if the load was dropped: nothing of it lands (spec §3.6, §9.1).
    pub(crate) fn load_gave(
        &self,
        load: &Arc<Load>,
        gave: LoadGave,
        failure: Option<Failure>,
        overtaken: impl FnOnce(RunId) -> bool,
    ) -> Option<LoadStep> {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        let owner: LoadOwner = awaited.as_deref().map(AwaitedLoads::owner_under_way)?;
        let step: LoadStep = AwaitedLoads::gave(&mut awaited, load, gave)?;
        // A later write: the load that waited, one its code handed over, or the item of a run after its own.
        let waits_on: bool = match awaited.as_deref() {
            Some(held) => gave == LoadGave::NoValue || held.owner_of_the_latest() != owner,
            None => false,
        } || matches!(owner, LoadOwner::Run(run) if overtaken(run));
        let ended: u32 = if waits_on { 0 } else { phase::PENDING | phase::FAILED };
        match failure {
            Some(failure) if waits_on => self.set_error(failure.into(), 0, 0),
            Some(failure) => self.fail(failure),
            None if gave != LoadGave::NoValue => self.succeed(ended | phase::AWAITS_FIRST_VALUE),
            // An output that has had no value goes on waiting for one.
            None if self.phase() & phase::AWAITS_FIRST_VALUE != 0 => {
                self.succeed(0);
                self.show_pending_beside(&awaited);
            }
            None => self.succeed(ended),
        }
        if awaited.is_none() {
            self.clear_bits(phase::HOLDS_LOAD);
        }
        Some(step)
    }

    /// The run `run` of the node's body has ended: `Ready`, unless the node failed or awaits a load of that run or from
    /// outside, whose `Pending` may be stabilized now; what an earlier run left it goes (spec §3.6).
    #[inline]
    pub(crate) fn body_ended(&self, run: RunId) -> DroppedLoads {
        if self.phase() & (phase::PENDING | phase::HOLDS_LOAD) == 0 {
            return DroppedLoads::default();
        }
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        let owner: Option<LoadOwner> = awaited.as_deref().map(AwaitedLoads::owner_of_the_latest);
        match owner {
            Some(LoadOwner::Outside) => self.show_pending_beside(&awaited),
            Some(LoadOwner::Run(of)) if of == run => self.show_pending_beside(&awaited),
            _ => {
                self.succeed(phase::PENDING);
                return self.let_go(&mut awaited);
            }
        }
        DroppedLoads::default()
    }

    /// The body of the node fails it, or its parents do, and its last run is over with that: first, so that no emit for the
    /// run ends the failure. The loads that runs emitted for the node's own value, which go (spec §3.6, §9.2).
    pub(crate) fn last_run_fails(&self) -> DroppedLoads {
        self.transition(phase::LAST_RUN_FAILED, 0);
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        if AwaitedLoads::are_of_the_body(&awaited) { self.let_go(&mut awaited) } else { DroppedLoads::default() }
    }

    /// Whether the node has failed since its last run started.
    #[inline]
    pub(crate) fn last_run_has_failed(&self) -> bool {
        self.phase() & phase::LAST_RUN_FAILED != 0
    }

    /// An output's: its host-node failed with `failure`, and it with that, whatever landed before; the loads of the body it
    /// lets go of, and whether it lost what its next value alone brings back, those or a value it failed for (spec §9.2).
    pub(crate) fn fail_with_the_host(&self, failure: &Arc<Failure>) -> (DroppedLoads, bool) {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        if self.is_ghost() {
            return (DroppedLoads::default(), false);
        }
        // One from outside is nothing of the host-node's: it goes on, and its value ends the failure.
        let of_the_body: DroppedLoads =
            if AwaitedLoads::are_of_the_body(&awaited) { self.let_go(&mut awaited) } else { DroppedLoads::default() };
        let failed_by_itself: bool = self.phase() & (phase::FAILED | phase::FAILED_BY_HOST) == phase::FAILED;
        let lost: bool = failed_by_itself || !of_the_body.is_empty();
        let by_host: u32 = if lost { 0 } else { phase::FAILED_BY_HOST };
        self.set_error(failure.clone(), phase::FAILED | by_host, phase::PENDING | phase::STABILIZED_PENDING);
        (of_the_body, lost)
    }

    /// An output's: its host-node is not `Failed`. One that failed with it and lost nothing shows what it did before.
    pub(crate) fn recover_with_the_host(&self) {
        if self.phase() & phase::FAILED_BY_HOST == 0 {
            return;
        }
        let awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        let shown: u32 = self.phase();
        if shown & phase::FAILED_BY_HOST == 0 {
            return;
        }
        if shown & (phase::AWAITS_FIRST_VALUE | phase::HOLDS_LOAD) != 0 {
            self.transition(phase::PENDING, 0);
        }
        self.succeed(phase::FAILED);
        self.show_pending_beside(&awaited);
    }

    /// Whether it is `Failed`; a ghost fails no more.
    pub(crate) fn has_failed(&self) -> bool {
        !self.is_ghost() && self.phase() & phase::FAILED != 0
    }

    /// Whether the node awaits a load, the latest write, that its own body handed over.
    pub(crate) fn awaits_a_load_of_its_body(&self) -> bool {
        AwaitedLoads::are_of_the_body(&self.awaited.lock())
    }

    /// Lets go of every load the node awaits; its phase is the caller's to change.
    pub(crate) fn drop_every_load(&self) -> DroppedLoads {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        self.let_go(&mut awaited)
    }

    /// Lets the `Pending` of a run whose poll left it suspended be stabilized, if it is still pending (spec §7.6).
    pub(crate) fn show_pending(&self) {
        if self.phase() & phase::HOLDS_LOAD == 0 {
            self.stabilize_pending();
        } else {
            self.show_pending_beside(&self.awaited.lock());
        }
    }

    /// As `show_pending`, with the loads locked: a load yet to be polled for the first time says it itself, once it has
    /// been, as its value may be there at once.
    fn show_pending_beside(&self, awaited: &AwaitedLoadsSlot) {
        if !awaited.as_deref().is_some_and(AwaitedLoads::first_poll_is_due) {
            self.stabilize_pending();
        }
    }

    fn stabilize_pending(&self) {
        let show = |bits: u32| (bits & phase::PENDING != 0).then_some(bits | phase::STABILIZED_PENDING);
        let _ = self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, show);
    }

    /// Lets the `Pending` of `load`, whose first poll left it awaited, be stabilized unless something dropped it since;
    /// the windows to deliver that poll into.
    pub(crate) fn show_pending_for(&self, load: &Arc<Load>) -> HeldWindows {
        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();
        let ended: Option<HeldWindows> =
            awaited.as_deref_mut().and_then(|awaited: &mut AwaitedLoads| awaited.first_poll_ended(load));
        if ended.is_some() {
            self.stabilize_pending();
        }
        ended.unwrap_or_default()
    }

    /// Clears `bits` for a success, an item, a run's end or a write, and the error with them unless the node
    /// stays failed (spec §3.4).
    #[inline]
    pub(crate) fn succeed(&self, bits: u32) {
        // A `Pending` cleared is no longer stabilized, nor a failure anyone's.
        let bits: u32 = if bits & phase::PENDING != 0 { bits | phase::STABILIZED_PENDING } else { bits };
        let bits: u32 = if bits & phase::FAILED != 0 { bits | phase::FAILED_BY_HOST } else { bits };
        let was: u32 = self.phase();
        // No error to clear, and a failure, which comes with one, is not cleared here: the bits alone.
        if was & phase::ERRORED == 0 && bits & phase::FAILED == 0 {
            if was & bits != 0 {
                self.clear_bits(bits);
            }
            return;
        }
        // Under the record's lock, so a failure landing meanwhile keeps its record and its bit together.
        self.error.update(|record: &mut Option<Arc<Failure>>| {
            let update = |was: u32| -> Option<u32> {
                let now: u32 = was & !bits;
                Some(if now & phase::FAILED == 0 { now & !phase::ERRORED } else { now })
            };
            let now: u32 = match self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, update) {
                Ok(was) | Err(was) => update(was).unwrap_or(was),
            };
            if now & phase::ERRORED == 0 {
                *record = None;
            }
        });
    }

    /// Records a failure as the node's error and enters `Failed`; a ghost shows what its `disposed` option says instead.
    pub(crate) fn fail(&self, failure: impl Into<Arc<Failure>>) {
        if self.is_ghost() {
            return;
        }
        let ended: u32 = phase::PENDING | phase::STABILIZED_PENDING | phase::FAILED_BY_HOST;
        self.set_error(failure.into(), phase::FAILED, ended);
    }

    /// Records `failure` as the node's error, and sets `set` and clears `clear` with it.
    fn set_error(&self, failure: Arc<Failure>, set: u32, clear: u32) {
        // The record and its bit change together, under the record's lock (spec §3.4).
        let previous: Option<Arc<Failure>> = self.error.update(|record: &mut Option<Arc<Failure>>| {
            self.transition(set | phase::ERRORED, clear);
            record.replace(failure)
        });
        drop(previous);
    }

    /// Every part a crate gave the node, as a change it cannot tell apart changes them all (spec §7.6).
    #[inline]
    pub(crate) fn every_part(&self) -> SubNodeSet {
        SubNodeSet::first(self.stamps.parts())
    }

    /// Notifies `changes()` streams of a new value.
    #[inline]
    pub(crate) fn notify_changes(&self) {
        // A stream sets this, then fences, then reads the value; a write takes the cell (a word's count by
        // a SeqCst exchange, any other value's lock) before this SeqCst load. Either that read sees the
        // change or this load sees the stream: a word is read without a lock, so release and acquire alone
        // would let both miss.
        if !self.streamed.load(Ordering::SeqCst) {
            return;
        }
        crate::engine::graph::node::wake_streams(&self.changes);
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::access::sub_nodes::SubNode;
    use crate::api::handle::SourceHandle;
    use crate::engine::fixtures::{SITE, source};
    use crate::engine::graph::node::NodeRef;

    /// Puts `visible` in the phase `bits`, with an error record if `record`.
    fn put(visible: &VisibleState, bits: u32, record: bool) {
        visible.phase.store(bits, Ordering::SeqCst);
        visible.error.update(|slot: &mut Option<Arc<Failure>>| {
            *slot = record.then(|| Arc::new(Failure::new("probe", SITE)));
        });
    }

    /// The phase and whether it holds an error record.
    fn seen(visible: &VisibleState) -> (u32, bool) {
        (visible.phase(), visible.error.load_full().is_some())
    }

    use phase::{ERRORED, FAILED, GHOST, PENDING, STABILIZED_PENDING};

    #[test]
    fn an_error_shows_only_while_its_bit_is_set() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        // The bit and the record each decide, and the bit decides first.
        for (bits, record, shown) in [
            (0, false, false),
            (0, true, false),
            (PENDING, true, false),
            (ERRORED, false, false),
            (ERRORED, true, true),
            (ERRORED | FAILED, true, true),
            (ERRORED | PENDING, true, true),
        ] {
            put(erased.visible_state(), bits, record);
            assert_eq!(erased.visible_state().error().is_some(), shown, "phase {bits}, record {record}");
        }
        put(erased.visible_state(), 0, false);
    }

    #[test]
    fn a_suspended_run_shows_pending_only_while_it_is_pending() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        for (was, then) in
            [(0, 0), (PENDING, PENDING | STABILIZED_PENDING), (FAILED | ERRORED, FAILED | ERRORED), (GHOST, GHOST)]
        {
            put(erased.visible_state(), was, false);
            erased.visible_state().show_pending();
            assert_eq!(erased.visible_state().phase(), then, "from phase {was}");
        }
        put(erased.visible_state(), 0, false);
    }

    #[test]
    fn succeeding_clears_its_bits_and_the_error_unless_the_node_stays_failed() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let shown: u32 = PENDING | STABILIZED_PENDING;
        // (phase before, error record before, bits cleared, phase after, error record after)
        let cases: [(u32, bool, u32, u32, bool); 13] = [
            // A pending that was shown is cleared with its show, and a shown one alone is kept.
            (shown, false, PENDING, 0, false),
            (shown, false, FAILED, shown, false),
            (PENDING, false, PENDING, 0, false),
            (GHOST | shown, false, PENDING, GHOST, false),
            // A bit that is not set changes nothing, and nor does one that is not asked for.
            (0, false, PENDING, 0, false),
            (GHOST, false, PENDING | FAILED, GHOST, false),
            // A failed node with an error: cleared with its failure, the error goes with it.
            (FAILED | ERRORED, true, FAILED, 0, false),
            (FAILED | ERRORED | PENDING, true, PENDING | FAILED, 0, false),
            // A failure the bits leave stays, with its error.
            (FAILED | ERRORED, true, PENDING, FAILED | ERRORED, true),
            (FAILED | ERRORED | shown, true, PENDING, FAILED | ERRORED, true),
            // An error without a failure (a failed node that ran again) goes at the next success.
            (ERRORED, true, PENDING, 0, false),
            (ERRORED | GHOST, true, PENDING | FAILED, GHOST, false),
            (ERRORED | PENDING, true, FAILED, PENDING, false),
        ];
        for (before, record, bits, after, kept) in cases {
            put(erased.visible_state(), before, record);
            erased.visible_state().succeed(bits);
            assert_eq!(
                seen(erased.visible_state()),
                (after, kept),
                "phase {before} (record {record}) after clearing {bits}"
            );
        }
        put(erased.visible_state(), 0, false);
    }

    #[test]
    fn failing_sets_the_failure_and_the_error_and_ends_the_pending() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        for before in [0, PENDING | STABILIZED_PENDING, PENDING] {
            put(erased.visible_state(), before, false);
            erased.visible_state().fail(Failure::new("first", SITE));
            assert_eq!(seen(erased.visible_state()), (FAILED | ERRORED, true), "from phase {before}");
            erased.visible_state().fail(Failure::new("second", SITE));
            assert_eq!(
                erased.visible_state().error().map(|failure: Arc<Failure>| failure.message.clone()).as_deref(),
                Some("second")
            );
        }
        put(erased.visible_state(), GHOST, false);
        erased.visible_state().fail(Failure::new("third", SITE));
        assert_eq!(seen(erased.visible_state()), (GHOST, false), "a ghost shows no failure of a run");
        put(erased.visible_state(), 0, false);
    }

    #[test]
    fn the_own_value_of_a_node_without_outputs_is_stamped_by_its_version() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        node.set(1);
        let written: Stamp = erased.visible_state().version.load(Ordering::SeqCst);
        assert!(written.is_some());
        assert_eq!(erased.sub_node_stamp(SubNode::NODE), written);
        // Neither its state nor its error moved, and a part it lacks has no stamp.
        assert_eq!(erased.sub_node_stamp(SubNode::STATE), Stamp::NONE);
        assert_eq!(erased.sub_node_stamp(SubNode::part_at(0)), Stamp::NONE);
    }
}
