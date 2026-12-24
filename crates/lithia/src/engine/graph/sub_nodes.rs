// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: named parts of one node's value, each with the stamp of its own last change, and the
//! node's state and error stamps (spec §7.6).

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::state::Failure;
use crate::engine::graph::flicker::Stabilized;
use crate::engine::graph::ids::{Atomic, Stamp};
use crate::engine::graph::outputs::OutputCells;
use crate::engine::sync::{ArcCell, AtomicU32, Mutex};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The stamps a node reads of its parents, and a host-node's outputs, boxed apart from its header so a node with
/// neither pays one pointer there.
pub(crate) struct SubNodeRecord {
    /// By parent index: the sub-nodes read of a parent with sub-nodes; one parent's inline.
    pub(crate) reads: Reads,
    /// A host-node's outputs, sub-nodes 1 and up of its value; empty for any other node (spec §3.7, §7.6).
    pub(crate) outputs: OutputCells,
}

/// The sub-nodes a node reads of each parent, by parent index; one parent's kept inline.
pub(crate) type Reads = smallvec::SmallVec<[Option<Read>; 1]>;

/// The sub-nodes a child reads of one parent, and that parent's stamps.
pub(crate) struct Read {
    pub(crate) mask: SubNodeSet,
    pub(crate) versions: Arc<SubNodeStamps>,
}

impl SubNodeRecord {
    /// The box for a node with `reads` or `outputs`, or none when it has neither: a source without outputs.
    pub(crate) fn boxed(reads: Reads, outputs: OutputCells) -> Option<Box<SubNodeRecord>> {
        (reads.iter().any(Option::is_some) || !outputs.is_empty()).then(|| Box::new(SubNodeRecord { reads, outputs }))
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

/// A node's stamp record, sized by `S`: its sub-node count and whether they are its own, the stabilized state and
/// error, each sub-node's change stamp, the state and error stamps, the version (unless shared) and the newest one.
pub(crate) struct Slots<S: ?Sized> {
    count: u8,
    /// Whether the node has sub-nodes of its own, outputs or a crate's, rather than its value alone.
    own: bool,
    /// Held by a stabilization while it compares and records what is stabilized.
    pub(super) stabilized: Mutex<()>,
    /// The kind of state stabilized and whether an error was, read without the lock; written under it.
    pub(super) stabilized_kind: AtomicU32,
    /// The stabilized error, read without the lock, as `Header::error` is; written under it (spec §3.4).
    pub(super) stabilized_error: ArcCell<Failure>,
    /// The channel of the streams of the node's state and error, made by the first one (spec §3.4).
    pub(crate) watchers: Mutex<Option<crate::engine::graph::node::ChangeSender>>,
    stamps: S,
}

/// The stamp record with its stamps unsized, so they share the `Arc`'s one allocation; a sub-node never
/// changed holds `Stamp::NONE`.
pub(crate) type SubNodeStamps = Slots<[Atomic<Stamp>]>;

/// Slots after the sub-nodes': the state and error stamps', the version's unless the node has no sub-nodes of its
/// own, and the newest stabilized stamp's.
const EXTRA: usize = 4;

/// The slots a record with `count` sub-nodes needs, whether they are its `own` or its value alone.
fn needed(count: u8, own: bool) -> usize {
    usize::from(count) + if own { EXTRA } else { EXTRA - 1 }
}

/// The record built with `N` stamp slots, `N` at least those `needed`.
fn sized<const N: usize>(count: u8, own: bool, stabilized: Stabilized) -> Arc<SubNodeStamps> {
    let stamps: [Atomic<Stamp>; N] = std::array::from_fn(|_: usize| Atomic::new(Stamp::NONE));
    let stabilized_kind: AtomicU32 = AtomicU32::new(stabilized.word());
    let stabilized_error: ArcCell<Failure> = ArcCell::new(stabilized.error);
    Arc::new(Slots {
        count,
        own,
        stabilized: Mutex::new(()),
        stabilized_kind,
        stabilized_error,
        watchers: Mutex::new(None),
        stamps,
    })
}

/// The mask of a read of every sub-node and neither the state nor the error stamp, which tests the version alone:
/// every sub-node a node may have, so no mask a crate names for fewer of its sub-nodes equals it.
pub(crate) const WHOLE: SubNodeSet = SubNodeSet::VALUES;

impl SubNodeStamps {
    /// The record of a node whose value is its one sub-node, stabilized `Pending` if it starts `pending` (spec §7.6).
    pub(crate) fn plain(pending: bool) -> Arc<SubNodeStamps> {
        SubNodeStamps::with(1, false, pending)
    }

    /// The record of a node with `count` sub-nodes of its own, stabilized `Pending` if it starts `pending`.
    pub(crate) fn new(count: u8, pending: bool) -> Arc<SubNodeStamps> {
        SubNodeStamps::with(count, true, pending)
    }

    fn with(count: u8, own: bool, pending: bool) -> Arc<SubNodeStamps> {
        assert!(
            (1..=SubNode::VALUES).contains(&count),
            "lithia: a node has 1 to {} sub-nodes, not {count}",
            SubNode::VALUES
        );
        let stabilized: Stabilized =
            Stabilized { kind: if pending { Stabilized::PENDING } else { Stabilized::READY }, error: None };
        // Built at the smallest of a few fixed sizes that holds every slot, so it unsizes into one `Arc`.
        match needed(count, own) {
            0..=4 => sized::<4>(count, own, stabilized),
            5..=8 => sized::<8>(count, own, stabilized),
            9..=12 => sized::<12>(count, own, stabilized),
            13..=16 => sized::<16>(count, own, stabilized),
            17..=24 => sized::<24>(count, own, stabilized),
            25..=32 => sized::<32>(count, own, stabilized),
            33..=48 => sized::<48>(count, own, stabilized),
            _ => sized::<{ SubNode::VALUES as usize + EXTRA }>(count, own, stabilized),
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

    /// The newest stabilized stamp's slot, the last.
    fn stabilized(&self) -> &Atomic<Stamp> {
        &self.stamps[needed(self.count, self.own) - 1]
    }

    /// The sub-nodes and state and error stamps among `sub_nodes` that this node has.
    fn known(&self, sub_nodes: SubNodeSet) -> SubNodeSet {
        sub_nodes.intersection(self.all().union(SubNodeSet::STATE_AND_ERROR))
    }

    /// The newest stamp the state or the error stamp took, or `Stamp::NONE`.
    pub(crate) fn stabilized_stamp(&self) -> Stamp {
        self.stabilized().load(Ordering::Acquire)
    }

    /// Records `stamp` as the last change of every sub-node in `changed`, in time linear in their number,
    /// as the version if it names a sub-node, and as the newest stabilized stamp if it names a state or error stamp.
    pub(crate) fn set(&self, changed: SubNodeSet, stamp: Stamp) {
        let known: SubNodeSet = self.known(changed);
        for sub_node in known.iter() {
            let slot: &Atomic<Stamp> = &self.stamps[self.slot(sub_node)];
            // A stabilization moves the state and error stamps under its lock, and an output's first emit the state
            // stamp under its host-node's write lock, each with a stamp taken there: the newer stays.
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
            self.stabilized().fetch_max(stamp, Ordering::Release);
        }
    }

    /// The newest change among the sub-nodes in `reads`, or `Stamp::NONE`: a whole read's (`WHOLE`) from the
    /// version, the state and error stamps' together from the stabilized stamp, any other's from its slot (spec §7.6).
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
                return newest.max(self.stabilized().load(Ordering::Acquire));
            }
            newest = newest.max(self.stamps[self.slot(sub_node)].load(Ordering::Acquire));
        }
        newest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stabilization_under_way_is_never_found_stabilized_already_without_the_lock() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        assert!(versions.stabilized_already(Stabilized::READY, false));
        let stabilized: Stamp = versions.stabilize(|| {
            // Another stabilization's change lands while this one reads: its compare without the lock must take the
            // lock.
            assert!(!versions.stabilized_already(Stabilized::READY, false), "a stabilization under way is busy");
            assert_eq!(versions.last_stabilized_kind(), Stabilized::READY, "and readers still see what was stabilized");
            Stabilized { kind: Stabilized::PENDING, error: None }
        });
        assert!(stabilized.is_some() && versions.stabilized_already(Stabilized::PENDING, false));
        assert_eq!(versions.stabilize(|| Stabilized { kind: Stabilized::PENDING, error: None }), Stamp::NONE);
        assert!(
            versions.stabilized_already(Stabilized::PENDING, false),
            "an unchanged stabilization leaves it as it was"
        );
    }

    #[test]
    fn stamp_records_hold_every_stamp_in_one_allocation() {
        for count in 1..=SubNode::VALUES {
            let versions: Arc<SubNodeStamps> = SubNodeStamps::new(count, false);
            assert!(versions.stamps.len() >= needed(count, true), "{count} sub-nodes");
            // At the smallest of a few sizes that holds them: a larger one costs every such node its memory.
            let slack: usize = needed(count, true) / 2 + 3;
            assert!(
                versions.stamps.len() <= needed(count, true) + slack,
                "{count} sub-nodes in {} slots",
                versions.stamps.len()
            );
            let stamp: Stamp = crate::engine::graph::ids::stamp();
            versions.set(SubNodeSet::values(count).union(SubNodeSet::STATE_AND_ERROR), stamp);
            assert_eq!(versions.newest(SubNode::value(count - 1).into()), stamp);
            assert_eq!(versions.newest(SubNode::ERROR.into()), stamp);
            assert_eq!(versions.newest(WHOLE), stamp);
            // Slots past the stabilized stamp's are never written.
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
        let sub_nodes: SubNodeRecord = SubNodeRecord { reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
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
        assert!(SubNodeRecord::boxed(smallvec::smallvec![], Box::new([])).is_none());
        let read: Read = Read { mask: WHOLE, versions: SubNodeStamps::plain(false) };
        assert!(SubNodeRecord::boxed(smallvec::smallvec![Some(read)], Box::new([])).is_some());
    }

    #[test]
    fn a_plain_record_keeps_its_version_in_its_values_slot() {
        let plain: Arc<SubNodeStamps> = SubNodeStamps::plain(false);
        assert_eq!(plain.stamps.len(), 4, "its value, the state and error stamps and the newest stabilized stamp");
        let (value, stabilized): (Stamp, Stamp) =
            (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        plain.set(plain.all(), value);
        plain.set(SubNode::STATE.into(), stabilized);
        assert_eq!((plain.newest(WHOLE), plain.newest(SubNode::value(0).into())), (value, value));
        assert_eq!((plain.newest(SubNode::STATE.into()), plain.stabilized_stamp()), (stabilized, stabilized));
        assert_eq!(plain.newest(SubNode::ERROR.into()), Stamp::NONE);
    }

    #[test]
    fn a_release_of_a_change_the_reader_has_seen_is_still_handed_over() {
        // The release's own change, seen by the last run: its reader's version may be newer than it, which
        // settles the reader's children, so only a change strictly older than the release is dropped.
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        let read: Read = Read { mask: SubNode::value(0).into(), versions: versions.clone() };
        let sub_nodes: SubNodeRecord = SubNodeRecord { reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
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
    fn a_state_stabilized_already_is_stabilized_again_only_where_an_error_may_differ() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        assert!(versions.stabilized_already(Stabilized::READY, false));
        assert!(!versions.stabilized_already(Stabilized::PENDING, false));
        versions.stabilize(|| Stabilized { kind: Stabilized::GHOST, error: None });
        assert!(
            versions.stabilized_already(Stabilized::GHOST, false)
                && !versions.stabilized_already(Stabilized::READY, false)
        );
        versions.stabilize(|| Stabilized { kind: Stabilized::FAILED, error: Some(failure()) });
        assert!(!versions.stabilized_already(Stabilized::FAILED, true), "an error may change while the kind stays");
        // Pending with the error kept: the kind stabilized, but an error now, or one stabilized then, takes the lock's
        // compare.
        versions.stabilize(|| Stabilized { kind: Stabilized::PENDING, error: Some(failure()) });
        assert!(!versions.stabilized_already(Stabilized::PENDING, true));
        assert!(
            !versions.stabilized_already(Stabilized::PENDING, false),
            "the stabilized error is cleared by stabilizing none"
        );
        versions.stabilize(|| Stabilized { kind: Stabilized::PENDING, error: None });
        assert!(versions.stabilized_already(Stabilized::PENDING, false));
    }

    #[test]
    fn the_state_and_error_stamps_move_apart() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::plain(false);
        let error: Arc<Failure> = failure();
        let failed: Stamp = versions.stabilize(|| Stabilized { kind: Stabilized::FAILED, error: Some(error.clone()) });
        assert_eq!((versions.newest(SubNode::STATE.into()), versions.newest(SubNode::ERROR.into())), (failed, failed));
        // A rerun keeps the error: the state alone moves.
        let pending: Stamp =
            versions.stabilize(|| Stabilized { kind: Stabilized::PENDING, error: Some(error.clone()) });
        assert_eq!((versions.newest(SubNode::STATE.into()), versions.newest(SubNode::ERROR.into())), (pending, failed));
        // Failing anew from `Failed`, with no `Pending` stabilized between: the error alone moves.
        versions.stabilize(|| Stabilized { kind: Stabilized::FAILED, error: Some(error) });
        let anew: Stamp = versions.stabilize(|| Stabilized { kind: Stabilized::FAILED, error: Some(failure()) });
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
        // A stabilized state or error moves its stamps, not the version: a reader of the value sees no change.
        versions.set(SubNodeSet::STATE_AND_ERROR, three);
        assert_eq!(versions.newest(all), two);
        assert_eq!(versions.newest(all.union(SubNodeSet::STATE_AND_ERROR)), three);
        // Some of the sub-nodes: their own slots.
        assert_eq!(versions.newest(SubNode::value(2).into()), one);
        assert_eq!(versions.newest(SubNode::value(1).into()), Stamp::NONE);
    }

    #[test]
    fn a_reader_of_both_the_state_and_error_stamps_takes_the_newest_stabilized_stamp() {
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
        // The error stamp's own slot, not the newest stabilized stamp's, which the state stamp moved after it.
        let later: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        let (early, late): (Stamp, Stamp) = (crate::engine::graph::ids::stamp(), crate::engine::graph::ids::stamp());
        later.set(SubNode::ERROR.into(), early);
        later.set(SubNode::STATE.into(), late);
        assert_eq!(later.newest(SubNode::ERROR.into()), early);
        // A sub-node newer than the stabilized stamp, and one the read does not name.
        versions.set(SubNode::value(1).into(), four);
        assert_eq!(versions.newest(output), four);
        versions.set(SubNode::value(0).into(), crate::engine::graph::ids::stamp());
        assert_eq!(versions.newest(output), four);
    }
}
