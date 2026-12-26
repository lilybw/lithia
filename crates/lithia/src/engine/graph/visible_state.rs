// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node shows: its phase, error, version and the stamps of its sub-nodes, and the streams that watch them (spec
//! §3.4, §5.3, §7.6).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Failure;
use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::ids::{AtomicBitsCell, Stamp};
use crate::engine::graph::node::ChangeSender;
use crate::engine::graph::sub_nodes::SubNodeStamps;
use crate::engine::sync::{ArcCell, AtomicBool, AtomicU32, Mutex};

/// Bits of a node's phase word; its `State` derives from it, and whether it holds an error (spec §5.3).
pub(crate) mod phase {
    /// A run is in flight and has produced no item yet.
    pub(crate) const PENDING: u32 = 1;
    /// The last run panicked, its parents failed the node, or its runtime shut down.
    pub(crate) const FAILED: u32 = 2;
    /// The node was disposed.
    pub(crate) const GHOST: u32 = 4;
    /// The node holds an error: its latest failure, until its next success (spec §3.4).
    pub(crate) const ERRORED: u32 = 8;
    /// Beside `PENDING`, and cleared with it: `Pending` is stabilized, as from the node's creation to its first item,
    /// and once a poll leaves a run suspended; until then it passes, and the node stabilizes nothing (spec §7.6).
    pub(crate) const STABILIZED_PENDING: u32 = 16;
    /// Beside `PENDING`, and cleared with it: only the node's own value is still awaited, so its outputs are not pending
    /// with it (spec §3.7 rule 5).
    pub(crate) const OWN_VALUE_ONLY: u32 = 32;
}

/// What a node shows its readers besides its value; every node has one.
pub(crate) struct VisibleState {
    /// The newest change of its own value or a part; `stamps` and a host-node's outputs keep each one's (spec §7.6).
    pub(crate) version: AtomicBitsCell<Stamp>,
    /// Its state and error stamps, what it stabilized, and the stamps of the parts a crate gives it (spec §7.6).
    pub(crate) stamps: Arc<SubNodeStamps>,
    /// Its latest failure, held until its next success, whatever its state; changed only under its lock, with
    /// the `ERRORED` bit (spec §3.4).
    pub(crate) error: ArcCell<Failure>,
    /// The `changes()` channel, made by the first stream.
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    /// Its state, and whether it holds an error: bits of `phase`.
    pub(crate) phase: AtomicU32,
    /// Set once a change stream exists, so a change on a node without one takes no lock.
    pub(crate) streamed: AtomicBool,
}

impl VisibleState {
    /// What a new node shows: pending if it has a body, no error and no change yet.
    #[inline]
    pub(crate) fn new(has_body: bool, stamps: Arc<SubNodeStamps>) -> VisibleState {
        VisibleState {
            version: AtomicBitsCell::new(Stamp::NONE),
            stamps,
            error: ArcCell::new(None),
            changes: Mutex::new(None),
            phase: AtomicU32::new(if has_body { phase::PENDING | phase::STABILIZED_PENDING } else { 0 }),
            streamed: AtomicBool::new(false),
        }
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
        self.transition(phase::PENDING, phase::FAILED | phase::OWN_VALUE_ONLY);
    }

    /// Lets the `Pending` of a run whose poll left it suspended be stabilized, if it is still pending (spec §7.6).
    pub(crate) fn show_pending(&self) {
        let show = |bits: u32| (bits & phase::PENDING != 0).then_some(bits | phase::STABILIZED_PENDING);
        let _ = self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, show);
    }

    /// Clears `bits` for a success, an item, a run's end or a write, and the error with them unless the node
    /// stays failed (spec §3.4).
    #[inline]
    pub(crate) fn succeed(&self, bits: u32) {
        // A `Pending` cleared is no longer stabilized.
        let bits: u32 = if bits & phase::PENDING != 0 {
            bits | phase::STABILIZED_PENDING | phase::OWN_VALUE_ONLY
        } else {
            bits
        };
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

    /// Records a failure as the node's error and enters `Failed`.
    pub(crate) fn fail(&self, failure: Failure) {
        let failure: Arc<Failure> = Arc::new(failure);
        // The record and its bit change together, under the record's lock (spec §3.4).
        let previous: Option<Arc<Failure>> = self.error.update(|record: &mut Option<Arc<Failure>>| {
            let ended: u32 = phase::PENDING | phase::STABILIZED_PENDING | phase::OWN_VALUE_ONLY;
            self.transition(phase::FAILED | phase::ERRORED, ended);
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
        for before in [0, PENDING | STABILIZED_PENDING, PENDING, GHOST | PENDING] {
            put(erased.visible_state(), before, false);
            erased.visible_state().fail(Failure::new("first", SITE));
            assert_eq!(
                seen(erased.visible_state()),
                ((before & GHOST) | FAILED | ERRORED, true),
                "from phase {before}"
            );
            erased.visible_state().fail(Failure::new("second", SITE));
            assert_eq!(
                erased.visible_state().error().map(|failure: Arc<Failure>| failure.message.clone()).as_deref(),
                Some("second")
            );
        }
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
