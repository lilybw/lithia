// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: named parts of one node's value, each with the stamp of its own last change, and the
//! node's status stamps (spec §7.6).

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::graph::ids::{Atomic, Stamp};
use crate::graph::outputs::Outputs;
use crate::status::Failure;
use crate::sync::{AtomicU32, Mutex};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// A node's change stamps and those it reads of its parents, and a host-node's outputs, boxed apart
/// from its header so a node with none of them pays one pointer there.
pub(crate) struct SubNodes {
    /// Each sub-node's last change and the status last told, for a node with sub-nodes; children reading
    /// some of them share it.
    pub(crate) versions: Option<Arc<SubNodeStamps>>,
    /// By parent index: the sub-nodes read of a parent with sub-nodes; one parent's inline.
    pub(crate) reads: Reads,
    /// A host-node's outputs, sub-nodes 1 and up of its value; empty for any other node (spec §3.7, §7.6).
    pub(crate) outputs: Outputs,
}

/// The sub-nodes a node reads of each parent, by parent index; one parent's kept inline.
pub(crate) type Reads = smallvec::SmallVec<[Option<Read>; 1]>;

/// A status as the status stamps compare it: its kind, and the failure when failed.
pub(crate) struct Told {
    pub(crate) kind: u8,
    pub(crate) failure: Option<Arc<Failure>>,
}

impl Told {
    pub(crate) const READY: u8 = 0;
    pub(crate) const PENDING: u8 = 1;
    pub(crate) const FAILED: u8 = 2;
    pub(crate) const GHOST: u8 = 3;

    /// The status stamps in which `now` differs from this, compared as `Arc`s for the failure.
    pub(crate) fn changed(&self, now: &Told) -> SubNodeSet {
        let failure: bool = match (&self.failure, &now.failure) {
            (Some(was), Some(is)) => !Arc::ptr_eq(was, is),
            (was, is) => was.is_some() != is.is_some(),
        };
        let status: SubNodeSet = if self.kind != now.kind { SubNode::STATUS.into() } else { SubNodeSet::EMPTY };
        if failure { status.with(SubNode::FAILURE) } else { status }
    }
}

/// The sub-nodes a child reads of one parent, and that parent's stamps.
pub(crate) struct Read {
    pub(crate) mask: SubNodeSet,
    pub(crate) versions: Arc<SubNodeStamps>,
}

impl SubNodes {
    /// The box for a node with `versions`, `reads` or `outputs`, or none when it has none of them.
    pub(crate) fn boxed(versions: Option<Arc<SubNodeStamps>>, reads: Reads, outputs: Outputs) -> Option<Box<SubNodes>> {
        (versions.is_some() || reads.iter().any(Option::is_some) || !outputs.is_empty())
            .then(|| Box::new(SubNodes { versions, reads, outputs }))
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

/// A node's stamp record, sized by `S`: its sub-node count, the status its children were last told, each sub-node's
/// change stamp, then the status stamps, the node's version (spec §7.6) and the newest told stamp.
pub(crate) struct Slots<S: ?Sized> {
    count: u8,
    /// The kind in `told`, readable without its lock; written under it whenever `told` changes.
    told_kind: AtomicU32,
    told: Mutex<Told>,
    stamps: S,
}

/// The stamp record with its stamps unsized, so they share the `Arc`'s one allocation; a sub-node never
/// changed holds `Stamp::NONE`.
pub(crate) type SubNodeStamps = Slots<[Atomic<Stamp>]>;

/// Slots after the sub-nodes': the two status stamps', the version's and the newest told stamp's.
const EXTRA: usize = 4;

/// The record built with `N` stamp slots, `N` at least the sub-node count plus `EXTRA`.
fn sized<const N: usize>(count: u8, told: Told) -> Arc<SubNodeStamps> {
    let stamps: [Atomic<Stamp>; N] = std::array::from_fn(|_: usize| Atomic::new(Stamp::NONE));
    Arc::new(Slots { count, told_kind: AtomicU32::new(u32::from(told.kind)), told: Mutex::new(told), stamps })
}

/// The mask of a read of every sub-node and no status stamp, which tests the version alone: every
/// sub-node a node may have, so no mask a crate names for fewer of its sub-nodes equals it.
pub(crate) const WHOLE: SubNodeSet = SubNodeSet::VALUES;

impl SubNodeStamps {
    /// The record of a node with `count` sub-nodes, told `Pending` if it starts `pending`.
    pub(crate) fn new(count: u8, pending: bool) -> Arc<SubNodeStamps> {
        assert!(
            (1..=SubNode::VALUES).contains(&count),
            "lithia: a node has 1 to {} sub-nodes, not {count}",
            SubNode::VALUES
        );
        let told: Told = Told { kind: if pending { Told::PENDING } else { Told::READY }, failure: None };
        // Built at the smallest of a few fixed sizes that holds every slot, so it unsizes into one `Arc`.
        match usize::from(count) + EXTRA {
            0..=8 => sized::<8>(count, told),
            9..=12 => sized::<12>(count, told),
            13..=16 => sized::<16>(count, told),
            17..=24 => sized::<24>(count, told),
            25..=32 => sized::<32>(count, told),
            33..=48 => sized::<48>(count, told),
            _ => sized::<{ SubNode::VALUES as usize + EXTRA }>(count, told),
        }
    }

    /// Every sub-node's bit.
    pub(crate) fn all(&self) -> SubNodeSet {
        SubNodeSet::values(self.count)
    }

    /// The slot of `sub_node`'s stamp: a sub-node's own, the status stamps' after them.
    fn slot(&self, sub_node: SubNode) -> usize {
        if sub_node.is_status_stamp() {
            usize::from(self.count) + usize::from(sub_node.index() - SubNode::VALUES)
        } else {
            usize::from(sub_node.index())
        }
    }

    /// The version's slot, after the status stamps'.
    fn version(&self) -> &Atomic<Stamp> {
        &self.stamps[usize::from(self.count) + 2]
    }

    /// The newest told stamp's slot, after the version's.
    fn told(&self) -> &Atomic<Stamp> {
        &self.stamps[usize::from(self.count) + 3]
    }

    /// The sub-nodes and status stamps among `sub_nodes` that this node has.
    fn known(&self, sub_nodes: SubNodeSet) -> SubNodeSet {
        sub_nodes.intersection(self.all().union(SubNodeSet::STATUS_STAMPS))
    }

    /// Records `stamp` as the last change of every sub-node in `changed`, in time linear in their number,
    /// as the version if it names a sub-node, and as the newest told stamp if it names a status stamp.
    pub(crate) fn set(&self, changed: SubNodeSet, stamp: Stamp) {
        let known: SubNodeSet = self.known(changed);
        for sub_node in known.iter() {
            self.stamps[self.slot(sub_node)].store(stamp, Ordering::Release);
        }
        // After the sub-nodes, as the header's version is (spec §11.4 step 5). Every change of a sub-node
        // comes here under the node's write lock with a stamp taken under it, so the slot only rises.
        if !known.intersection(SubNodeSet::VALUES).is_empty() {
            self.version().store(stamp, Ordering::Release);
        }
        // After the status stamps' own; only `tell` names them, under its lock, so it only rises.
        if !known.intersection(SubNodeSet::STATUS_STAMPS).is_empty() {
            self.told().store(stamp, Ordering::Release);
        }
    }

    /// The newest change among the sub-nodes in `reads`, or `Stamp::NONE`: a whole read's (`WHOLE`) from
    /// the version, both status stamps' from the told stamp, any other's from its own slot (spec §7.6).
    pub(crate) fn newest(&self, reads: SubNodeSet) -> Stamp {
        if reads == WHOLE {
            return self.version().load(Ordering::Acquire);
        }
        let known: SubNodeSet = self.known(reads);
        let mut newest: Stamp = Stamp::NONE;
        for sub_node in known.iter() {
            // The status stamps come last, status first; tested only there, so a read of sub-nodes
            // alone pays nothing for it.
            if sub_node.is_status_stamp() && sub_node == SubNode::STATUS && known.contains(SubNode::FAILURE) {
                return newest.max(self.told().load(Ordering::Acquire));
            }
            newest = newest.max(self.stamps[self.slot(sub_node)].load(Ordering::Acquire));
        }
        newest
    }

    /// Whether a status of kind `kind`, not failed, is what the children were last told, read without
    /// the lock: telling it would change nothing (spec §7.6).
    #[inline(always)]
    pub(crate) fn told_already(&self, kind: u8) -> bool {
        // A failure may change while the kind stays `FAILED`, so only the lock's compare can tell.
        kind != Told::FAILED && self.told_kind.load(Ordering::Acquire) == u32::from(kind)
    }

    /// Records `now` as what the children are told; moves the status stamps it changes and returns
    /// the stamp, or none if nothing changed.
    pub(crate) fn tell(&self, now: Told) -> Stamp {
        let mut told: crate::sync::MutexGuard<'_, Told> = self.told.lock();
        let changed: SubNodeSet = told.changed(&now);
        if changed.is_empty() {
            return Stamp::NONE;
        }
        let stamp: Stamp = crate::graph::ids::stamp();
        self.set(changed, stamp);
        // Under the lock, so the copy changes only where a locked compare would see the change.
        self.told_kind.store(u32::from(now.kind), Ordering::Release);
        *told = now;
        stamp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_without_sub_nodes_pays_one_pointer() {
        // The header's field is one pointer; a parent read partially, three words in its child, one of
        // them kept inline in the child's box.
        assert_eq!(std::mem::size_of::<Option<Box<SubNodes>>>(), std::mem::size_of::<usize>());
        assert_eq!(std::mem::size_of::<Option<Read>>(), 3 * std::mem::size_of::<usize>());
    }

    #[test]
    fn stamp_records_hold_every_stamp_in_one_allocation() {
        for count in 1..=SubNode::VALUES {
            let versions: Arc<SubNodeStamps> = SubNodeStamps::new(count, false);
            assert!(versions.stamps.len() >= usize::from(count) + EXTRA, "{count} sub-nodes");
            let stamp: Stamp = crate::graph::ids::stamp();
            versions.set(SubNodeSet::values(count).union(SubNodeSet::STATUS_STAMPS), stamp);
            assert_eq!(versions.newest(SubNode::value(count - 1).into()), stamp);
            assert_eq!(versions.newest(SubNode::FAILURE.into()), stamp);
            assert_eq!(versions.newest(WHOLE), stamp);
            // Slots past the told stamp's are never written.
            assert!(
                versions.stamps[usize::from(count) + EXTRA..]
                    .iter()
                    .all(|slot: &Atomic<Stamp>| { slot.load(Ordering::Relaxed) == Stamp::NONE })
            );
        }
    }

    #[test]
    fn a_release_hands_a_reader_only_changes_of_its_sub_nodes() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(2, false);
        let read: Read = Read { mask: SubNode::value(1).into(), versions: versions.clone() };
        let sub_nodes: SubNodes =
            SubNodes { versions: None, reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
        let (one, two, three): (Stamp, Stamp, Stamp) =
            (crate::graph::ids::stamp(), crate::graph::ids::stamp(), crate::graph::ids::stamp());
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
    fn a_node_with_nothing_to_box_has_no_box() {
        let none: Option<Box<SubNodes>> = SubNodes::boxed(None, smallvec::smallvec![], Box::new([]));
        assert!(none.is_none());
        let only_reads: Reads = smallvec::smallvec![None];
        assert!(SubNodes::boxed(None, only_reads, Box::new([])).is_none());
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        assert!(SubNodes::boxed(Some(versions.clone()), smallvec::smallvec![], Box::new([])).is_some());
        let read: Read = Read { mask: WHOLE, versions };
        assert!(SubNodes::boxed(None, smallvec::smallvec![Some(read)], Box::new([])).is_some());
    }

    #[test]
    fn a_release_of_a_change_the_reader_has_seen_is_still_handed_over() {
        // The release's own change, seen by the last run: its reader's version may be newer than it, which
        // settles the reader's children, so only a change strictly older than the release is dropped.
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        let read: Read = Read { mask: SubNode::value(0).into(), versions: versions.clone() };
        let sub_nodes: SubNodes =
            SubNodes { versions: None, reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
        let (one, two): (Stamp, Stamp) = (crate::graph::ids::stamp(), crate::graph::ids::stamp());
        versions.set(SubNode::value(0).into(), one);
        assert_eq!(sub_nodes.stamp_for(0, one, one), one);
        assert_eq!(sub_nodes.stamp_for(0, one, two), one);
        assert_eq!(sub_nodes.stamp_for(0, two, two), Stamp::NONE);
    }

    #[test]
    fn a_status_told_already_is_told_again_only_where_a_failure_may_differ() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        assert!(versions.told_already(Told::READY));
        assert!(!versions.told_already(Told::PENDING));
        versions.tell(Told { kind: Told::GHOST, failure: None });
        assert!(versions.told_already(Told::GHOST) && !versions.told_already(Told::READY));
        static HELD: crate::site::SiteCounter = crate::site::SiteCounter::new();
        let site: crate::Site = crate::Site::__new("sub_nodes.rs", 1, 1, "tests", || "tests", "", "", "", &HELD);
        let failure: Arc<Failure> = Arc::new(Failure::new("failed", site));
        versions.tell(Told { kind: Told::FAILED, failure: Some(failure) });
        assert!(!versions.told_already(Told::FAILED), "a failure may change while the kind stays");
    }

    #[test]
    fn a_whole_reader_takes_the_newest_value_stamp_from_the_version() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(3, false);
        let all: SubNodeSet = WHOLE;
        let (one, two, three): (Stamp, Stamp, Stamp) =
            (crate::graph::ids::stamp(), crate::graph::ids::stamp(), crate::graph::ids::stamp());
        versions.set(SubNode::value(2).into(), one);
        versions.set(SubNode::value(0).into(), two);
        assert_eq!(versions.newest(all), two);
        // A told status moves the status stamps, not the version: a reader of the value sees no change.
        versions.set(SubNodeSet::STATUS_STAMPS, three);
        assert_eq!(versions.newest(all), two);
        assert_eq!(versions.newest(all.union(SubNodeSet::STATUS_STAMPS)), three);
        // Some of the sub-nodes: their own slots.
        assert_eq!(versions.newest(SubNode::value(2).into()), one);
        assert_eq!(versions.newest(SubNode::value(1).into()), Stamp::NONE);
    }

    #[test]
    fn a_reader_of_both_status_stamps_takes_the_newest_told_stamp() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(2, false);
        let output: SubNodeSet = SubNodeSet::from(SubNode::value(1)).union(SubNodeSet::STATUS_STAMPS);
        let (one, two, three, four): (Stamp, Stamp, Stamp, Stamp) = (
            crate::graph::ids::stamp(),
            crate::graph::ids::stamp(),
            crate::graph::ids::stamp(),
            crate::graph::ids::stamp(),
        );
        versions.set(SubNode::value(1).into(), one);
        assert_eq!(versions.newest(output), one);
        versions.set(SubNode::STATUS.into(), two);
        versions.set(SubNode::FAILURE.into(), three);
        assert_eq!(versions.newest(output), three);
        // One status stamp alone loads its own slot.
        assert_eq!(versions.newest(SubNode::STATUS.into()), two);
        assert_eq!(versions.newest(SubNode::FAILURE.into()), three);
        // The failure stamp's own slot, not the newest told stamp's, which the status stamp moved after it.
        let later: Arc<SubNodeStamps> = SubNodeStamps::new(1, false);
        let (early, late): (Stamp, Stamp) = (crate::graph::ids::stamp(), crate::graph::ids::stamp());
        later.set(SubNode::FAILURE.into(), early);
        later.set(SubNode::STATUS.into(), late);
        assert_eq!(later.newest(SubNode::FAILURE.into()), early);
        // A sub-node newer than the told stamp, and one the read does not name.
        versions.set(SubNode::value(1).into(), four);
        assert_eq!(versions.newest(output), four);
        versions.set(SubNode::value(0).into(), crate::graph::ids::stamp());
        assert_eq!(versions.newest(output), four);
    }
}
