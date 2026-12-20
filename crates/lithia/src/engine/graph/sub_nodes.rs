// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: named parts of one node's value, each with the stamp of its own last change, and the
//! node's state and error stamps (spec §7.6).

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::state::Failure;
use crate::engine::graph::ids::{Atomic, Stamp};
use crate::engine::graph::outputs::Outputs;
use crate::engine::sync::{ArcCell, AtomicU32, Mutex};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The stamps a node reads of its parents, and a host-node's outputs, boxed apart from its header so a node with
/// neither pays one pointer there.
pub(crate) struct SubNodes {
    /// By parent index: the sub-nodes read of a parent with sub-nodes; one parent's inline.
    pub(crate) reads: Reads,
    /// A host-node's outputs, sub-nodes 1 and up of its value; empty for any other node (spec §3.7, §7.6).
    pub(crate) outputs: Outputs,
}

/// The sub-nodes a node reads of each parent, by parent index; one parent's kept inline.
pub(crate) type Reads = smallvec::SmallVec<[Option<Read>; 1]>;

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
    const ERRORED: u32 = 4;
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
    fn word(&self) -> u32 {
        u32::from(self.kind) | if self.error.is_some() { Told::ERRORED } else { 0 }
    }
}

/// The sub-nodes a child reads of one parent, and that parent's stamps.
pub(crate) struct Read {
    pub(crate) mask: SubNodeSet,
    pub(crate) versions: Arc<SubNodeStamps>,
}

impl SubNodes {
    /// The box for a node with `reads` or `outputs`, or none when it has neither: a source without outputs.
    pub(crate) fn boxed(reads: Reads, outputs: Outputs) -> Option<Box<SubNodes>> {
        (reads.iter().any(Option::is_some) || !outputs.is_empty()).then(|| Box::new(SubNodes { reads, outputs }))
    }

    /// The change a release carrying `carry` from the parent at `index` hands this node, last run at
    /// `ran_at`: the newest change of the sub-nodes it reads there, capped at `carry`, or none if it saw it.
    #[inline(never)]
    pub(crate) fn stamp_for(&self, index: usize, carry: Stamp, ran_at: Stamp) -> Stamp {
        match self.reads.get(index).and_then(Option::as_ref) {
            Some(read) if carry.is_some() => {
                let newest: Stamp = read.versions.newest(read.mask);
                // Older than the release's change and seen: none of its sub-nodes changed for this node.
                if newest < carry && newest <= ran_at { Stamp::NONE } else { newest.min(carry) }
            }
            _ => carry,
        }
    }
}

/// A node's stamp record, sized by `S`: its sub-node count and whether they are its own, the state and error told,
/// each sub-node's change stamp, the state and error stamps, the version (unless shared) and the newest told stamp.
pub(crate) struct Slots<S: ?Sized> {
    count: u8,
    /// Whether the node has sub-nodes of its own, outputs or a crate's, rather than its value alone.
    own: bool,
    /// Held by a tell while it compares and records what is told.
    told: Mutex<()>,
    /// The kind of state told and whether an error was, read without the lock; written under it.
    told_kind: AtomicU32,
    /// The error told, read without the lock, as `Header::error` is; written under it (spec §3.4).
    told_error: ArcCell<Failure>,
    /// The channel of the streams of the node's state and error, made by the first one (spec §3.4).
    pub(crate) watchers: Mutex<Option<crate::engine::graph::node::ChangeSender>>,
    stamps: S,
}

/// The stamp record with its stamps unsized, so they share the `Arc`'s one allocation; a sub-node never
/// changed holds `Stamp::NONE`.
pub(crate) type SubNodeStamps = Slots<[Atomic<Stamp>]>;

/// Slots after the sub-nodes': the state and error stamps', the version's unless the node has no sub-nodes of its
/// own, and the newest told stamp's.
const EXTRA: usize = 4;

/// The slots a record with `count` sub-nodes needs, whether they are its `own` or its value alone.
fn needed(count: u8, own: bool) -> usize {
    usize::from(count) + if own { EXTRA } else { EXTRA - 1 }
}

/// The record built with `N` stamp slots, `N` at least those `needed`.
fn sized<const N: usize>(count: u8, own: bool, told: Told) -> Arc<SubNodeStamps> {
    let stamps: [Atomic<Stamp>; N] = std::array::from_fn(|_: usize| Atomic::new(Stamp::NONE));
    let told_kind: AtomicU32 = AtomicU32::new(told.word());
    let told_error: ArcCell<Failure> = ArcCell::new(told.error);
    Arc::new(Slots { count, own, told: Mutex::new(()), told_kind, told_error, watchers: Mutex::new(None), stamps })
}

/// The mask of a read of every sub-node and neither the state nor the error stamp, which tests the version alone:
/// every sub-node a node may have, so no mask a crate names for fewer of its sub-nodes equals it.
pub(crate) const WHOLE: SubNodeSet = SubNodeSet::VALUES;

impl SubNodeStamps {
    /// The record of a node whose value is its one sub-node, told `Pending` if it starts `pending` (spec §7.6).
    pub(crate) fn plain(pending: bool) -> Arc<SubNodeStamps> {
        SubNodeStamps::with(1, false, pending)
    }

    /// The record of a node with `count` sub-nodes of its own, told `Pending` if it starts `pending`.
    pub(crate) fn new(count: u8, pending: bool) -> Arc<SubNodeStamps> {
        SubNodeStamps::with(count, true, pending)
    }

    fn with(count: u8, own: bool, pending: bool) -> Arc<SubNodeStamps> {
        assert!(
            (1..=SubNode::VALUES).contains(&count),
            "lithia: a node has 1 to {} sub-nodes, not {count}",
            SubNode::VALUES
        );
        let told: Told = Told { kind: if pending { Told::PENDING } else { Told::READY }, error: None };
        // Built at the smallest of a few fixed sizes that holds every slot, so it unsizes into one `Arc`.
        match needed(count, own) {
            0..=4 => sized::<4>(count, own, told),
            5..=8 => sized::<8>(count, own, told),
            9..=12 => sized::<12>(count, own, told),
            13..=16 => sized::<16>(count, own, told),
            17..=24 => sized::<24>(count, own, told),
            25..=32 => sized::<32>(count, own, told),
            33..=48 => sized::<48>(count, own, told),
            _ => sized::<{ SubNode::VALUES as usize + EXTRA }>(count, own, told),
        }
    }

    /// Every sub-node's bit.
    pub(crate) fn all(&self) -> SubNodeSet {
        SubNodeSet::values(self.count)
    }

    /// Whether the node has sub-nodes of its own, rather than its value alone.
    pub(crate) fn own(&self) -> bool {
        self.own
    }

    /// The slot of `sub_node`'s stamp: a sub-node's own, the state and error stamps' after them.
    fn slot(&self, sub_node: SubNode) -> usize {
        if sub_node.is_state_or_error() {
            usize::from(self.count) + usize::from(sub_node.index() - SubNode::VALUES)
        } else {
            usize::from(sub_node.index())
        }
    }

    /// The version's slot: after the state and error stamps', or the value's own for a node whose value is its one
    /// sub-node.
    fn version(&self) -> &Atomic<Stamp> {
        &self.stamps[if self.own { usize::from(self.count) + 2 } else { 0 }]
    }

    /// The newest told stamp's slot, the last.
    fn told(&self) -> &Atomic<Stamp> {
        &self.stamps[needed(self.count, self.own) - 1]
    }

    /// The sub-nodes and state and error stamps among `sub_nodes` that this node has.
    fn known(&self, sub_nodes: SubNodeSet) -> SubNodeSet {
        sub_nodes.intersection(self.all().union(SubNodeSet::STATE_AND_ERROR))
    }

    /// The newest stamp the state or the error stamp took, or `Stamp::NONE`.
    pub(crate) fn told_stamp(&self) -> Stamp {
        self.told().load(Ordering::Acquire)
    }

    /// Records `stamp` as the last change of every sub-node in `changed`, in time linear in their number,
    /// as the version if it names a sub-node, and as the newest told stamp if it names a state or error stamp.
    pub(crate) fn set(&self, changed: SubNodeSet, stamp: Stamp) {
        let known: SubNodeSet = self.known(changed);
        for sub_node in known.iter() {
            let slot: &Atomic<Stamp> = &self.stamps[self.slot(sub_node)];
            // A tell moves the state and error stamps under its lock, and an output's first emit the state stamp under
            // its host-node's write lock, each with a stamp taken there: the newer stays.
            if sub_node.is_state_or_error() {
                slot.fetch_max(stamp, Ordering::Release);
            } else {
                slot.store(stamp, Ordering::Release);
            }
        }
        // After the sub-nodes, as the header's version is (spec §11.4 step 5). Every change of a sub-node
        // comes here under the node's write lock with a stamp taken under it, so the slot only rises.
        if self.own && !known.intersection(SubNodeSet::VALUES).is_empty() {
            self.version().store(stamp, Ordering::Release);
        }
        // After the state and error stamps' own, rising as they do.
        if !known.intersection(SubNodeSet::STATE_AND_ERROR).is_empty() {
            self.told().fetch_max(stamp, Ordering::Release);
        }
    }

    /// The newest change among the sub-nodes in `reads`, or `Stamp::NONE`: a whole read's (`WHOLE`) from
    /// the version, the state and error stamps' together from the told stamp, any other's from its own slot (spec §7.6).
    pub(crate) fn newest(&self, reads: SubNodeSet) -> Stamp {
        if reads == WHOLE {
            return self.version().load(Ordering::Acquire);
        }
        let known: SubNodeSet = self.known(reads);
        let mut newest: Stamp = Stamp::NONE;
        for sub_node in known.iter() {
            // The state and error stamps come last, state first; tested only there, so a read of sub-nodes
            // alone pays nothing for it.
            if sub_node.is_state_or_error() && sub_node == SubNode::STATE && known.contains(SubNode::ERROR) {
                return newest.max(self.told().load(Ordering::Acquire));
            }
            newest = newest.max(self.stamps[self.slot(sub_node)].load(Ordering::Acquire));
        }
        newest
    }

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
        let told: crate::engine::sync::MutexGuard<'_, ()> = self.told.lock();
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
        let stamp: Stamp = crate::engine::graph::ids::stamp();
        self.set(changed, stamp);
        drop(told);
        drop(was);
        stamp
    }

    /// Wakes the streams of the node's state and error after a tell that changed them, once no scheduling lock is
    /// held: a stream compares the stamps to tell a change of what it watches from another's (spec §11.4 step 1).
    pub(crate) fn wake(&self) {
        if let Some(sender) = self.watchers.lock().as_ref() {
            sender.send_modify(|seq: &mut crate::engine::graph::node::ChangeSeq| *seq = seq.wrapping_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tell_under_way_is_never_found_told_already_without_the_lock() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        assert!(versions.told_already(Told::READY, false));
        let told: Stamp = versions.tell(|| {
            // Another tell's change lands while this one reads: its compare without the lock must take the lock.
            assert!(!versions.told_already(Told::READY, false), "a tell under way is busy");
            assert_eq!(versions.last_told_kind(), Told::READY, "and readers still see what was told");
            Told { kind: Told::PENDING, error: None }
        });
        assert!(told.is_some() && versions.told_already(Told::PENDING, false));
        assert_eq!(versions.tell(|| Told { kind: Told::PENDING, error: None }), Stamp::NONE);
        assert!(versions.told_already(Told::PENDING, false), "an unchanged tell leaves it as it was");
    }

    #[test]
    fn stamp_records_hold_every_stamp_in_one_allocation() {
        for count in 1..=SubNode::VALUES {
            let versions: Arc<SubNodeStamps> = SubNodeStamps::new(count, false);
            assert!(versions.stamps.len() >= needed(count, true), "{count} sub-nodes");
            let stamp: Stamp = crate::engine::graph::ids::stamp();
            versions.set(SubNodeSet::values(count).union(SubNodeSet::STATE_AND_ERROR), stamp);
            assert_eq!(versions.newest(SubNode::value(count - 1).into()), stamp);
            assert_eq!(versions.newest(SubNode::ERROR.into()), stamp);
            assert_eq!(versions.newest(WHOLE), stamp);
            // Slots past the told stamp's are never written.
            assert!(
                versions.stamps[needed(count, true)..]
                    .iter()
                    .all(|slot: &Atomic<Stamp>| { slot.load(Ordering::Relaxed) == Stamp::NONE })
            );
        }
    }

    #[test]
    fn a_release_hands_a_reader_only_changes_of_its_sub_nodes() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(2, false);
        let read: Read = Read { mask: SubNode::value(1).into(), versions: versions.clone() };
        let sub_nodes: SubNodes = SubNodes { reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
        let (one, two, three): (Stamp, Stamp, Stamp) = (
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
        );
        versions.set(SubNode::value(1).into(), one);
        versions.set(SubNode::value(0).into(), two);
        // The second sub-node's change at `one`, not yet seen: handed over, though the release carries `two`.
        assert_eq!(sub_nodes.stamp_for(0, two, Stamp::NONE), one);
        // Seen, and older than the release's change: nothing.
        assert_eq!(sub_nodes.stamp_for(0, two, one), Stamp::NONE);
        // A later change of the sub-node read is capped at the release's own.
        versions.set(SubNode::value(1).into(), three);
        assert_eq!(sub_nodes.stamp_for(0, two, three), two);
        // A release carrying nothing hands nothing.
        assert_eq!(sub_nodes.stamp_for(0, Stamp::NONE, Stamp::NONE), Stamp::NONE);
    }

    #[test]
    fn only_a_node_that_reads_a_parent_or_has_outputs_has_a_box() {
        // A source without outputs reads nothing; a child keeps a read of each parent.
        assert!(SubNodes::boxed(smallvec::smallvec![], Box::new([])).is_none());
        let read: Read = Read { mask: WHOLE, versions: SubNodeStamps::plain(false) };
        assert!(SubNodes::boxed(smallvec::smallvec![Some(read)], Box::new([])).is_some());
    }

    #[test]
    fn a_plain_record_keeps_its_version_in_its_values_slot() {
        let plain: Arc<SubNodeStamps> = SubNodeStamps::plain(false);
        assert_eq!(plain.stamps.len(), 4, "its value, the state and error stamps and the newest told stamp");
        let (value, told): (Stamp, Stamp) = (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        plain.set(plain.all(), value);
        plain.set(SubNode::STATE.into(), told);
        assert_eq!((plain.newest(WHOLE), plain.newest(SubNode::value(0).into())), (value, value));
        assert_eq!((plain.newest(SubNode::STATE.into()), plain.told_stamp()), (told, told));
        assert_eq!(plain.newest(SubNode::ERROR.into()), Stamp::NONE);
    }

    #[test]
    fn a_release_of_a_change_the_reader_has_seen_is_still_handed_over() {
        // The release's own change, seen by the last run: its reader's version may be newer than it, which
        // settles the reader's children, so only a change strictly older than the release is dropped.
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        let read: Read = Read { mask: SubNode::value(0).into(), versions: versions.clone() };
        let sub_nodes: SubNodes = SubNodes { reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
        let (one, two): (Stamp, Stamp) = (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        versions.set(SubNode::value(0).into(), one);
        assert_eq!(sub_nodes.stamp_for(0, one, one), one);
        assert_eq!(sub_nodes.stamp_for(0, one, two), one);
        assert_eq!(sub_nodes.stamp_for(0, two, two), Stamp::NONE);
    }

    /// A failure for the tests, at a site of its own.
    fn failure() -> Arc<Failure> {
        static HELD: crate::api::site::SiteCounter = crate::api::site::SiteCounter::new();
        let site: crate::Site = crate::Site::__new("sub_nodes.rs", 1, 1, "tests", || "tests", "", "", "", &HELD);
        Arc::new(Failure::new("failed", site))
    }

    #[test]
    fn a_state_told_already_is_told_again_only_where_an_error_may_differ() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        assert!(versions.told_already(Told::READY, false));
        assert!(!versions.told_already(Told::PENDING, false));
        versions.tell(|| Told { kind: Told::GHOST, error: None });
        assert!(versions.told_already(Told::GHOST, false) && !versions.told_already(Told::READY, false));
        versions.tell(|| Told { kind: Told::FAILED, error: Some(failure()) });
        assert!(!versions.told_already(Told::FAILED, true), "an error may change while the kind stays");
        // Pending with the error kept: the kind told, but an error now, or one told then, takes the lock's compare.
        versions.tell(|| Told { kind: Told::PENDING, error: Some(failure()) });
        assert!(!versions.told_already(Told::PENDING, true));
        assert!(!versions.told_already(Told::PENDING, false), "the error told is cleared by telling none");
        versions.tell(|| Told { kind: Told::PENDING, error: None });
        assert!(versions.told_already(Told::PENDING, false));
    }

    #[test]
    fn the_state_and_error_stamps_move_apart() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::plain(false);
        let error: Arc<Failure> = failure();
        let failed: Stamp = versions.tell(|| Told { kind: Told::FAILED, error: Some(error.clone()) });
        assert_eq!((versions.newest(SubNode::STATE.into()), versions.newest(SubNode::ERROR.into())), (failed, failed));
        // A rerun keeps the error: the state alone moves.
        let pending: Stamp = versions.tell(|| Told { kind: Told::PENDING, error: Some(error.clone()) });
        assert_eq!((versions.newest(SubNode::STATE.into()), versions.newest(SubNode::ERROR.into())), (pending, failed));
        // Failing anew from `Failed`, with no `Pending` told between: the error alone moves.
        versions.tell(|| Told { kind: Told::FAILED, error: Some(error) });
        let anew: Stamp = versions.tell(|| Told { kind: Told::FAILED, error: Some(failure()) });
        assert!(versions.newest(SubNode::STATE.into()) < anew);
        assert_eq!(versions.newest(SubNode::ERROR.into()), anew);
        // Neither stamp moves the version, which a reader of the value tests.
        assert_eq!(versions.newest(WHOLE), Stamp::NONE);
        assert!(!versions.own() && SubNodeStamps::new(1, false).own());
    }

    #[test]
    fn a_whole_reader_takes_the_newest_value_stamp_from_the_version() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(3, false);
        let all: SubNodeSet = WHOLE;
        let (one, two, three): (Stamp, Stamp, Stamp) = (
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
        );
        versions.set(SubNode::value(2).into(), one);
        versions.set(SubNode::value(0).into(), two);
        assert_eq!(versions.newest(all), two);
        // A told state or error moves its stamps, not the version: a reader of the value sees no change.
        versions.set(SubNodeSet::STATE_AND_ERROR, three);
        assert_eq!(versions.newest(all), two);
        assert_eq!(versions.newest(all.union(SubNodeSet::STATE_AND_ERROR)), three);
        // Some of the sub-nodes: their own slots.
        assert_eq!(versions.newest(SubNode::value(2).into()), one);
        assert_eq!(versions.newest(SubNode::value(1).into()), Stamp::NONE);
    }

    #[test]
    fn a_reader_of_both_the_state_and_error_stamps_takes_the_newest_told_stamp() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(2, false);
        let output: SubNodeSet = SubNodeSet::from(SubNode::value(1)).union(SubNodeSet::STATE_AND_ERROR);
        let (one, two, three, four): (Stamp, Stamp, Stamp, Stamp) = (
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
            crate::engine::graph::ids::stamp(),
        );
        versions.set(SubNode::value(1).into(), one);
        assert_eq!(versions.newest(output), one);
        versions.set(SubNode::STATE.into(), two);
        versions.set(SubNode::ERROR.into(), three);
        assert_eq!(versions.newest(output), three);
        // The state or the error stamp alone loads its own slot.
        assert_eq!(versions.newest(SubNode::STATE.into()), two);
        assert_eq!(versions.newest(SubNode::ERROR.into()), three);
        // The error stamp's own slot, not the newest told stamp's, which the state stamp moved after it.
        let later: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        let (early, late): (Stamp, Stamp) = (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        later.set(SubNode::ERROR.into(), early);
        later.set(SubNode::STATE.into(), late);
        assert_eq!(later.newest(SubNode::ERROR.into()), early);
        // A sub-node newer than the told stamp, and one the read does not name.
        versions.set(SubNode::value(1).into(), four);
        assert_eq!(versions.newest(output), four);
        versions.set(SubNode::value(0).into(), crate::engine::graph::ids::stamp());
        assert_eq!(versions.newest(output), four);
    }
}
