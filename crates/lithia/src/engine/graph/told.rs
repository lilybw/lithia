// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The told protocol: what a node's children were last told of its state and its error, the stamps that move when
//! that changes, and the state and error its readers see (spec §3.4, §7.6, §11.4 step 1).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::handle::NodeHandle;
use crate::api::options::disposed::Ghost;
use crate::api::state::{Failure, State};
use crate::engine::graph::header::{Header, phase};
use crate::engine::graph::ids::{self, Stamp};
use crate::engine::graph::node::ChangeSeq;
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::sub_nodes::SubNodeStamps;
use crate::engine::sync::MutexGuard;

/// A state and an error as the state and error stamps compare them: the state's kind, and the error, which a
/// node holds apart from its state (spec §3.4).
pub(crate) struct Told {
    pub(crate) kind: u8,
    pub(crate) error: Option<Arc<Failure>>,
}

impl Told {
    pub(crate) const READY: u8 = 0;
    pub(crate) const PENDING: u8 = 1;
    pub(crate) const FAILED: u8 = 2;
    pub(crate) const GHOST: u8 = 3;
    /// Beside a told kind, in the copy read without the lock: the error told was some.
    pub(super) const ERRORED: u32 = 4;
    /// The told kind's bits in that copy.
    const KIND: u32 = 3;
    /// Beside them while a tell holds the lock, so no compare without it finds the state told already.
    const BUSY: u32 = 8;

    /// The stamps in which `now` differs from a state of kind `kind` with the error `error`: the state stamp for its
    /// kind, the error stamp for its error, compared by identity.
    fn changed(kind: u8, error: Option<&Failure>, now: &Told) -> SubNodeSet {
        let error: bool = match (error, now.error.as_deref()) {
            (Some(was), Some(is)) => !std::ptr::eq(was, is),
            (was, is) => was.is_some() != is.is_some(),
        };
        let state: SubNodeSet = if kind != now.kind { SubNode::STATE.into() } else { SubNodeSet::EMPTY };
        if error { state.with(SubNode::ERROR) } else { state }
    }

    /// The copy of this read without the lock: the kind, and whether an error was told.
    pub(super) fn word(&self) -> u32 {
        u32::from(self.kind) | if self.error.is_some() { Told::ERRORED } else { 0 }
    }
}

impl Header {
    /// The node's state as its children were last told it, which its readers see: never one it passes through
    /// untold, such as a synchronous run's `Pending`; a ghost shows what its `disposed` option names (spec §3.4, §5.3).
    pub(crate) fn state(&self) -> State {
        match self.stamps.last_told_kind() {
            Told::PENDING => State::Pending,
            Told::FAILED => State::Failed,
            Told::GHOST => State::Ghost,
            _ => State::Ready,
        }
    }

    /// The error its children were last told, which its readers see (spec §3.4, §7.6).
    pub(crate) fn told_error(&self) -> Option<Arc<Failure>> {
        self.stamps.last_told_error()
    }

    /// For a node about to release its children: moves the state stamp or the error stamp where its state or error
    /// changed since it last told them; the stamp to raise the release's carry to, or none (spec §7.6). The caller
    /// wakes their streams, once it holds no scheduling lock (spec §11.4 step 1).
    #[inline(always)]
    pub(crate) fn tell(&self) -> Stamp {
        let bits: u32 = self.phase();
        // A state of the kind last told, with no error now or then, is tested without the lock.
        if self.stamps.told_already(self.told_kind(bits), bits & phase::ERRORED != 0) {
            Stamp::NONE
        } else {
            self.tell_state()
        }
    }

    /// Tells the state and error read under the told lock: one read before another tell's change and recorded
    /// after it would leave the children told what the node no longer holds (spec §11.4 step 1).
    #[inline(never)]
    fn tell_state(&self) -> Stamp {
        self.stamps.tell(|| Told { kind: self.told_kind(self.phase()), error: self.error() })
    }

    /// The kind of state its children are told, from the phase `bits` alone, so every tell decides it alike.
    #[inline(always)]
    fn told_kind(&self, bits: u32) -> u8 {
        if bits & phase::GHOST != 0 {
            match self.shape.disposed.0 {
                Ghost::Fail => Told::GHOST,
                Ghost::Mask => Told::READY,
                Ghost::Pend => Told::PENDING,
            }
        } else if bits & phase::FAILED != 0 {
            Told::FAILED
        } else if bits & (phase::PENDING | phase::SHOWN_PENDING) == phase::PENDING | phase::SHOWN_PENDING {
            Told::PENDING
        } else {
            Told::READY
        }
    }
}

impl SubNodeStamps {
    /// Whether a state of kind `kind`, with no error, is what the children were last told, read without the lock:
    /// telling it would change nothing (spec §7.6).
    #[inline(always)]
    pub(crate) fn told_already(&self, kind: u8, errored: bool) -> bool {
        // An error may change while the kind stays, `Failed` or `Pending` after a failure, so only the lock's
        // compare can tell; a kind told with no error is told again if an error was told with it.
        !errored && self.told_kind.load(Ordering::SeqCst) == u32::from(kind)
    }

    /// The kind of state the children were last told, read without the lock.
    pub(crate) fn last_told_kind(&self) -> u8 {
        u8::try_from(self.told_kind.load(Ordering::SeqCst) & Told::KIND).unwrap_or(Told::READY)
    }

    /// The error the children were last told.
    pub(crate) fn last_told_error(&self) -> Option<Arc<Failure>> {
        self.told_error.load_full()
    }

    /// Records what `now` reads under the lock as what the children are told; moves the state and error stamps it
    /// changes and returns the stamp, or none if nothing changed. Its streams are woken apart, by `wake`.
    pub(crate) fn tell(&self, now: impl FnOnce() -> Told) -> Stamp {
        let told: MutexGuard<'_, ()> = self.told.lock();
        // Busy before the state is read: a tell whose change this read misses finds it busy, takes the lock after this
        // one and tells its change, where finding it told already it would leave this one's record (spec §11.4 step 1).
        let word: u32 = self.told_kind.fetch_or(Told::BUSY, Ordering::SeqCst);
        let now: Told = now();
        let kind: u8 = u8::try_from(word & Told::KIND).unwrap_or(Told::READY);
        let changed: SubNodeSet = self.told_error.with(|error: Option<&Failure>| Told::changed(kind, error, &now));
        if changed.is_empty() {
            self.told_kind.store(word, Ordering::SeqCst);
            return Stamp::NONE;
        }
        // What is told first, its stamp after, as a value before its version: a run whose `ran_at` is at or above
        // the stamp reads it (spec §11.4 step 5). Under the lock, so the copy changes only where a locked compare would
        // see the change.
        let (now_word, error): (u32, Option<Arc<Failure>>) = (now.word(), now.error);
        let (was, ()): (Option<Arc<Failure>>, ()) = self.told_error.swap_then(error, || ());
        self.told_kind.store(now_word, Ordering::SeqCst);
        let stamp: Stamp = ids::stamp();
        self.set(changed, stamp);
        drop(told);
        drop(was);
        stamp
    }

    /// Wakes the streams of the node's state and error after a tell that changed them, once no scheduling lock is
    /// held: a stream compares the stamps to tell a change of what it watches from another's (spec §11.4 step 1).
    pub(crate) fn wake(&self) {
        if let Some(sender) = self.watchers.lock().as_ref() {
            sender.send_modify(|seq: &mut ChangeSeq| *seq = seq.wrapping_add(1));
        }
    }
}

impl NodeHandle {
    /// The node's state as last told; an output's is its host-node's, and `Pending` until it is first emitted (spec
    /// §3.4, §3.7 rule 5).
    pub(crate) fn state(&self) -> State {
        let state: State = self.0.header().state();
        match (self.1, state) {
            (Some(index), State::Ready)
                if self
                    .0
                    .header()
                    .outputs()
                    .get(index as usize)
                    .is_some_and(|output: &Arc<dyn AnyOutput>| !output.is_emitted()) =>
            {
                State::Pending
            }
            _ => state,
        }
    }

    /// The node's error as last told, an output's its host-node's (spec §3.4, §3.7 rule 5).
    pub(crate) fn error(&self) -> Option<Arc<Failure>> {
        self.0.header().told_error()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::fixtures::{SITE, source};

    #[test]
    fn a_failed_node_tells_each_new_error_though_its_kind_stays() {
        let node: crate::api::handle::SourceNode<u32> = source();
        let erased: crate::engine::graph::node::NodeRef = node.node.erased();
        let header: &Header = erased.header();
        let fail = |message: &str| {
            header.phase.store(phase::FAILED | phase::ERRORED, Ordering::SeqCst);
            header.error.update(|slot: &mut Option<Arc<Failure>>| *slot = Some(Arc::new(Failure::new(message, SITE))));
        };
        assert!(!header.tell().is_some(), "ready, as it was told");
        fail("first");
        assert!(header.tell().is_some());
        assert!(!header.tell().is_some(), "told already");
        fail("second");
        assert!(header.tell().is_some(), "another error of the same kind");
        assert!(!header.tell().is_some());
        header.phase.store(0, Ordering::SeqCst);
        header.error.update(|slot: &mut Option<Arc<Failure>>| *slot = None);
        assert!(header.tell().is_some(), "ready again, with no error");
    }

    #[test]
    fn an_error_that_comes_with_a_kind_told_without_one_is_told() {
        let node: crate::api::handle::SourceNode<u32> = source();
        let erased: crate::engine::graph::node::NodeRef = node.node.erased();
        let header: &Header = erased.header();
        let error = |bits: u32| {
            header.phase.store(bits, Ordering::SeqCst);
            header.error.update(|slot: &mut Option<Arc<Failure>>| *slot = Some(Arc::new(Failure::new("error", SITE))));
        };
        header.phase.store(phase::PENDING | phase::SHOWN_PENDING, Ordering::SeqCst);
        assert!(header.tell().is_some(), "pending, with no error");
        error(phase::PENDING | phase::SHOWN_PENDING | phase::ERRORED);
        assert!(header.tell().is_some(), "pending still, with an error");
        assert!(!header.tell().is_some());
        header.phase.store(0, Ordering::SeqCst);
        header.error.update(|slot: &mut Option<Arc<Failure>>| *slot = None);
        assert!(header.tell().is_some(), "ready, with no error");
        error(phase::ERRORED);
        assert!(header.tell().is_some(), "ready still, with an error");
    }

    #[test]
    fn a_node_is_told_the_kind_its_phase_names() {
        let node: crate::api::handle::SourceNode<u32> = source();
        let erased: crate::engine::graph::node::NodeRef = node.node.erased();
        let header: &Header = erased.header();
        let (pending, shown): (u32, u32) = (phase::PENDING, phase::SHOWN_PENDING);
        for (bits, kind) in [
            (0, Told::READY),
            (pending, Told::READY),
            (shown, Told::READY),
            (pending | shown, Told::PENDING),
            (phase::FAILED, Told::FAILED),
            (phase::FAILED | pending | shown, Told::FAILED),
            (phase::GHOST, Told::GHOST),
            (phase::GHOST | phase::FAILED | pending | shown, Told::GHOST),
        ] {
            assert_eq!(header.told_kind(bits), kind, "phase {bits}");
        }
    }
}
