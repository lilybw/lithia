// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Flicker suppression: the state and error a node last stabilized for its children, the stamps that move when
//! they change, and the stabilized state and error its readers see (spec §3.4, §7.6, §11.4 step 1).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::NodeHandle;
use crate::api::options::disposed::Ghost;
use crate::api::state::{Failure, State};
use crate::engine::graph::ids::{self, Stamp};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::sub_nodes::SubNodeStamps;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::engine::sync::MutexGuard;

/// A state and an error as the state and error stamps compare them: the state's kind, and the error, which a
/// node holds apart from its state (spec §3.4).
pub(crate) struct Stabilized {
    pub(crate) kind: u8,
    pub(crate) error: Option<Arc<Failure>>,
}

impl Stabilized {
    pub(crate) const READY: u8 = 0;
    pub(crate) const PENDING: u8 = 1;
    pub(crate) const FAILED: u8 = 2;
    pub(crate) const GHOST: u8 = 3;
    /// Beside a stabilized kind, in the copy read without the lock: the stabilized error was some.
    pub(super) const ERRORED: u32 = 4;
    /// The stabilized kind's bits in that copy.
    const KIND: u32 = 3;
    /// Beside them while a stabilization holds the lock, so no compare without it finds the state stabilized already.
    const BUSY: u32 = 8;

    /// Whether `now` differs from a state of kind `kind` with the error `error` in its state's kind and in its error,
    /// compared by identity: the state's and the error's sub-nodes it changes.
    fn changed(kind: u8, error: Option<&Failure>, now: &Stabilized) -> (bool, bool) {
        let error: bool = match (error, now.error.as_deref()) {
            (Some(was), Some(is)) => !std::ptr::eq(was, is),
            (was, is) => was.is_some() != is.is_some(),
        };
        (kind != now.kind, error)
    }

    /// The state a stabilized kind names.
    fn state_of(kind: u8) -> State {
        match kind {
            Stabilized::PENDING => State::Pending,
            Stabilized::FAILED => State::Failed,
            Stabilized::GHOST => State::Ghost,
            _ => State::Ready,
        }
    }

    /// The copy of this read without the lock: the kind, and whether an error was stabilized.
    pub(super) fn word(&self) -> u32 {
        u32::from(self.kind) | if self.error.is_some() { Stabilized::ERRORED } else { 0 }
    }
}

impl VisibleState {
    /// The node's stabilized state, which its readers see: never one it passes through without stabilizing it, such
    /// as a synchronous run's `Pending`; a ghost shows what its `disposed` option names (spec §3.4, §5.3).
    pub(crate) fn state(&self) -> State {
        Stabilized::state_of(self.stamps.last_stabilized_kind())
    }

    /// The state and error a stabilization would stabilize now, the kind its phase decides and its error, or none while
    /// a run's `Pending` passes (spec §7.6).
    #[cfg(lithia_loom)]
    pub(crate) fn current_state_and_error(&self, ghost: Ghost) -> Option<(State, Option<Arc<Failure>>)> {
        stabilized_kind(ghost, self.phase()).map(|kind: u8| (Stabilized::state_of(kind), self.error()))
    }

    /// The node's stabilized error, which its readers see (spec §3.4, §7.6).
    pub(crate) fn stabilized_error(&self) -> Option<Arc<Failure>> {
        self.stamps.last_stabilized_error()
    }

    /// Moves the state or error stamp of a node about to release its children where either changed since it last
    /// stabilized them; the stamp to raise the release's carry to, or none (spec §7.6). A ghost shows as `ghost` says.
    #[inline(always)]
    pub(crate) fn stabilize(&self, ghost: Ghost) -> Stamp {
        // The caller wakes their streams, once it holds no scheduling lock (spec §11.4 step 1).
        // After the caller's change of the phase, before the copy of what was stabilized is read (spec §11.4 step 1).
        crate::engine::sync::seq_cst_handshake();
        let bits: u32 = self.phase();
        match stabilized_kind(ghost, bits) {
            // A passing `Pending` leaves what was stabilized as it is; a state of the kind last stabilized, with no
            // error now or then, is tested without the lock.
            None => Stamp::NONE,
            Some(kind) if self.stamps.stabilized_already(kind, bits & phase::ERRORED != 0) => Stamp::NONE,
            Some(_) => self.stabilize_state(ghost),
        }
    }

    /// Stabilizes the state and error read under the stabilization lock: one read before another stabilization's change
    /// and recorded after it would leave stabilized what the node no longer holds (spec §11.4 step 1).
    #[inline(never)]
    fn stabilize_state(&self, ghost: Ghost) -> Stamp {
        self.stamps
            .stabilize(|| stabilized_kind(ghost, self.phase()).map(|kind: u8| Stabilized { kind, error: self.error() }))
    }
}

/// The kind of state a node stabilizes for its children, from its phase `bits` and what a ghost of it shows alone, so
/// every stabilization decides it alike; none while a run's `Pending` passes, as the node holds neither what it last
/// stabilized nor `Ready` until the run suspends, publishes or ends, or the run after it does (spec §7.6).
#[inline(always)]
fn stabilized_kind(ghost: Ghost, bits: u32) -> Option<u8> {
    if bits & phase::GHOST != 0 {
        Some(match ghost {
            Ghost::Fail => Stabilized::GHOST,
            Ghost::Mask => Stabilized::READY,
            Ghost::Pend => Stabilized::PENDING,
        })
    } else if bits & phase::FAILED != 0 {
        Some(Stabilized::FAILED)
    } else if bits & phase::PENDING == 0 {
        Some(Stabilized::READY)
    } else {
        (bits & phase::STABILIZED_PENDING != 0).then_some(Stabilized::PENDING)
    }
}

impl SubNodeStamps {
    /// Whether a state of kind `kind`, with no error, is the one last stabilized, read without the lock: stabilizing
    /// it would change nothing (spec §7.6).
    #[inline(always)]
    pub(crate) fn stabilized_already(&self, kind: u8, errored: bool) -> bool {
        // An error may change while the kind stays, `Failed` or `Pending` after a failure, so only the lock's
        // compare can tell; a kind stabilized with no error is stabilized again if an error was stabilized with it.
        !errored && self.stabilized_kind.load(Ordering::SeqCst) == u32::from(kind)
    }

    /// The kind of state last stabilized, read without the lock.
    pub(crate) fn last_stabilized_kind(&self) -> u8 {
        u8::try_from(self.stabilized_kind.load(Ordering::SeqCst) & Stabilized::KIND).unwrap_or(Stabilized::READY)
    }

    /// The error last stabilized.
    pub(crate) fn last_stabilized_error(&self) -> Option<Arc<Failure>> {
        self.stabilized_error.load_full()
    }

    /// Records what `now` reads under the lock, if anything, as the stabilized state and error; moves the state and
    /// error stamps it changes and returns the stamp, or none if nothing changed. Its streams are woken apart, by `wake`.
    pub(crate) fn stabilize(&self, now: impl FnOnce() -> Option<Stabilized>) -> Stamp {
        let stabilized: MutexGuard<'_, ()> = self.stabilized.lock();
        // Busy before the state is read: a stabilization whose change this read misses finds it busy, takes the lock
        // after this one and stabilizes its change, where finding it stabilized already it would leave this one's
        // record (spec §11.4 step 1).
        let word: u32 = self.stabilized_kind.fetch_or(Stabilized::BUSY, Ordering::SeqCst);
        crate::engine::sync::seq_cst_handshake();
        let Some(now): Option<Stabilized> = now() else {
            self.stabilized_kind.store(word, Ordering::SeqCst);
            return Stamp::NONE;
        };
        let kind: u8 = u8::try_from(word & Stabilized::KIND).unwrap_or(Stabilized::READY);
        let (state, error): (bool, bool) =
            self.stabilized_error.with(|error: Option<&Failure>| Stabilized::changed(kind, error, &now));
        if !state && !error {
            self.stabilized_kind.store(word, Ordering::SeqCst);
            return Stamp::NONE;
        }
        // What is stabilized first, its stamp after, as a value before its version: a run whose `ran_at` is at or
        // above the stamp reads it (spec §11.4 step 5). Under the lock, so the copy changes only where a locked compare
        // would see the change, and busy until the stamp is set: a stabilization that finds it stabilized already then
        // finds its stamp too.
        let (now_word, now_error): (u32, Option<Arc<Failure>>) = (now.word(), now.error);
        let (was, ()): (Option<Arc<Failure>>, ()) = self.stabilized_error.swap_then(now_error, || ());
        self.stabilized_kind.store(now_word | Stabilized::BUSY, Ordering::SeqCst);
        let stamp: Stamp = ids::next_stamp();
        for (changed, sub_node) in [(state, SubNode::STATE), (error, SubNode::ERROR)] {
            if changed {
                self.set_state_or_error(sub_node, stamp);
            }
        }
        self.stabilized_kind.store(now_word, Ordering::SeqCst);
        drop(stabilized);
        drop(was);
        stamp
    }

    /// Wakes the streams of the node's state and error after a stabilization that changed them, once no scheduling lock
    /// is held: a stream compares the stamps to tell a change of what it watches from another's (spec §11.4 step 1).
    pub(crate) fn wake(&self) {
        crate::engine::graph::node::wake_streams(&self.watchers);
    }
}

impl NodeHandle {
    /// The node's stabilized state; an output's is its host-node's, and `Pending` until it is first emitted
    /// (spec §3.4, §3.7 rule 5).
    pub(crate) fn state(&self) -> State {
        let state: State = self.node.visible_state().state();
        let Some(output) = self.output() else { return state };
        // A wait for the host-node's own value alone is not its outputs'.
        let own_only: bool = self.node.visible_state().phase() & phase::OWN_VALUE_ONLY != 0;
        match state {
            State::Pending | State::Failed if !own_only => state,
            State::Ghost => state,
            _ if output.latest().failure().is_some() => State::Failed,
            _ if output.latest().is_awaiting() || !output.is_emitted() => State::Pending,
            _ => State::Ready,
        }
    }

    /// The output's cell, for an output's handle.
    fn output(&self) -> Option<&Arc<dyn AnyOutput>> {
        self.node.outputs().get(self.output_index? as usize)
    }

    /// The node's stabilized error, an output's its host-node's (spec §3.4, §3.7 rule 5).
    pub(crate) fn error(&self) -> Option<Arc<Failure>> {
        let error: Option<Arc<Failure>> = self.node.visible_state().stabilized_error();
        let Some(output) = self.output() else { return error };
        let own_only: bool = self.node.visible_state().phase() & phase::OWN_VALUE_ONLY != 0;
        error.filter(|_: &Arc<Failure>| !own_only).or_else(|| output.latest().failure())
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::fixtures::{SITE, source};

    #[test]
    fn a_failed_node_stabilizes_each_new_error_though_its_kind_stays() {
        let node: crate::api::handle::SourceHandle<u32> = source();
        let erased: crate::engine::graph::node::NodeRef = node.node.erased();
        let fail = |message: &str| {
            erased.visible_state().phase.store(phase::FAILED | phase::ERRORED, Ordering::SeqCst);
            erased
                .visible_state()
                .error
                .update(|slot: &mut Option<Arc<Failure>>| *slot = Some(Arc::new(Failure::new(message, SITE))));
        };
        assert!(!erased.stabilize().is_some(), "ready, as it was stabilized");
        fail("first");
        assert!(erased.stabilize().is_some());
        assert!(!erased.stabilize().is_some(), "stabilized already");
        fail("second");
        assert!(erased.stabilize().is_some(), "another error of the same kind");
        assert!(!erased.stabilize().is_some());
        erased.visible_state().phase.store(0, Ordering::SeqCst);
        erased.visible_state().error.update(|slot: &mut Option<Arc<Failure>>| *slot = None);
        assert!(erased.stabilize().is_some(), "ready again, with no error");
    }

    #[test]
    fn an_error_that_comes_with_a_kind_stabilized_without_one_is_stabilized() {
        let node: crate::api::handle::SourceHandle<u32> = source();
        let erased: crate::engine::graph::node::NodeRef = node.node.erased();
        let error = |bits: u32| {
            erased.visible_state().phase.store(bits, Ordering::SeqCst);
            erased
                .visible_state()
                .error
                .update(|slot: &mut Option<Arc<Failure>>| *slot = Some(Arc::new(Failure::new("error", SITE))));
        };
        erased.visible_state().phase.store(phase::PENDING | phase::STABILIZED_PENDING, Ordering::SeqCst);
        assert!(erased.stabilize().is_some(), "pending, with no error");
        error(phase::PENDING | phase::STABILIZED_PENDING | phase::ERRORED);
        assert!(erased.stabilize().is_some(), "pending still, with an error");
        assert!(!erased.stabilize().is_some());
        erased.visible_state().phase.store(0, Ordering::SeqCst);
        erased.visible_state().error.update(|slot: &mut Option<Arc<Failure>>| *slot = None);
        assert!(erased.stabilize().is_some(), "ready, with no error");
        error(phase::ERRORED);
        assert!(erased.stabilize().is_some(), "ready still, with an error");
    }

    #[test]
    fn a_node_stabilizes_the_kind_its_phase_names() {
        let (pending, shown): (u32, u32) = (phase::PENDING, phase::STABILIZED_PENDING);
        for (bits, kind) in [
            (0, Some(Stabilized::READY)),
            (pending, None),
            (pending | phase::ERRORED, None),
            (shown, Some(Stabilized::READY)),
            (pending | shown, Some(Stabilized::PENDING)),
            (phase::FAILED, Some(Stabilized::FAILED)),
            (phase::FAILED | pending, Some(Stabilized::FAILED)),
            (phase::FAILED | pending | shown, Some(Stabilized::FAILED)),
            (phase::GHOST, Some(Stabilized::GHOST)),
            (phase::GHOST | phase::FAILED | pending | shown, Some(Stabilized::GHOST)),
        ] {
            assert_eq!(stabilized_kind(Ghost::Fail, bits), kind, "phase {bits}");
        }
    }
}
