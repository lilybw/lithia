// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: a node's own value, its state, its error and its parts, each with the stamp of its own last change,
//! each a parent of its own to the children that read it (spec §7.6).

use crate::access::sub_nodes::SubNode;
use crate::api::state::Failure;
use crate::engine::graph::flicker::Stabilized;
use crate::engine::graph::ids::{AtomicBitsCell, Stamp};
use crate::engine::sync::{ArcCell, AtomicU32, Mutex};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The sub-nodes one change changed, whose readers its release reaches: every one, or those listed (spec §7.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SubNodesChanged {
    /// Every sub-node: a run's change, or a change of a node with a body, which may have changed any.
    Every,
    /// The state and the error of the node and of each output: a write to a node with a body that began or ended a wait.
    EveryState,
    /// The sub-nodes listed, in ascending order, each once.
    Listed(smallvec::SmallVec<[SubNode; 2]>),
}

impl SubNodesChanged {
    /// No sub-node.
    pub(crate) fn none() -> SubNodesChanged {
        SubNodesChanged::Listed(smallvec::SmallVec::new())
    }

    /// The one sub-node `sub_node`.
    pub(crate) fn one(sub_node: SubNode) -> SubNodesChanged {
        SubNodesChanged::Listed(smallvec::smallvec![sub_node])
    }

    /// Whether a change of these reaches a reader of `sub_node`.
    #[inline]
    pub(crate) fn contains(&self, sub_node: SubNode) -> bool {
        match self {
            SubNodesChanged::Every => true,
            SubNodesChanged::EveryState => !sub_node.is_a_value(),
            SubNodesChanged::Listed(listed) => listed.binary_search(&sub_node).is_ok(),
        }
    }

    /// These and `sub_node`.
    pub(crate) fn with(mut self, sub_node: SubNode) -> SubNodesChanged {
        if let SubNodesChanged::Listed(listed) = &mut self
            && let Err(at) = listed.binary_search(&sub_node)
        {
            listed.insert(at, sub_node);
        }
        self
    }

    /// Whether a state or an error is among those listed.
    #[inline]
    pub(crate) fn names_a_state(&self) -> bool {
        match self {
            SubNodesChanged::Every | SubNodesChanged::EveryState => true,
            SubNodesChanged::Listed(listed) => listed.iter().any(|sub_node: &SubNode| !sub_node.is_a_value()),
        }
    }

    /// Whether an error is among those listed: a failure began or ended.
    #[inline]
    pub(crate) fn names_an_error(&self) -> bool {
        match self {
            SubNodesChanged::Every | SubNodesChanged::EveryState => true,
            SubNodesChanged::Listed(listed) => listed.iter().any(|sub_node: &SubNode| sub_node.is_an_error()),
        }
    }

    /// Those listed.
    pub(crate) fn listed(&self) -> &[SubNode] {
        match self {
            SubNodesChanged::Every | SubNodesChanged::EveryState => &[],
            SubNodesChanged::Listed(listed) => listed,
        }
    }

    /// The values among those listed.
    pub(crate) fn values(&self) -> impl Iterator<Item = SubNode> + '_ {
        self.listed().iter().copied().filter(|sub_node: &SubNode| sub_node.is_a_value())
    }

    /// These and `other`.
    pub(crate) fn union(self, other: SubNodesChanged) -> SubNodesChanged {
        match other {
            SubNodesChanged::Every | SubNodesChanged::EveryState => SubNodesChanged::Every,
            SubNodesChanged::Listed(listed) => listed.into_iter().fold(self, SubNodesChanged::with),
        }
    }
}

/// The change a release of what changed after `since`, up to `carry`, hands a reader of a sub-node last changed at
/// `changed`, last run at `ran_at`: that change capped at `carry`, or none if the release is not its and it was seen.
#[inline]
pub(crate) fn change_for(changed: Stamp, since: Stamp, carry: Stamp, ran_at: Stamp) -> Stamp {
    // One the release brings is handed over though seen, for `decide` to join the run that saw it (spec §7.2, §7.6).
    if changed < carry && changed <= since && changed <= ran_at { Stamp::NONE } else { changed.min(carry) }
}

/// A node's stamp record, sized by `S`: its count of parts, the stabilized state and error, the state's and the
/// error's change stamps, the newest of them, and the stamp of each part a crate gives it (spec §7.6).
pub(crate) struct StampRecord<S: ?Sized> {
    parts: u8,
    /// Held by a stabilization while it compares and records what is stabilized.
    pub(super) stabilized: Mutex<()>,
    /// The kind of state stabilized and whether an error was, read without the lock; written under it.
    pub(super) stabilized_kind: AtomicU32,
    /// The stabilized error, read without the lock, as `VisibleState::error` is; written under it (spec §3.4).
    pub(super) stabilized_error: ArcCell<Failure>,
    /// The channel of the streams of the node's state and error, made by the first one (spec §3.4).
    pub(crate) watchers: Mutex<Option<crate::engine::graph::node::ChangeSender>>,
    stamps: S,
}

/// The stamp record with its stamps unsized, so they share the `Arc`'s one allocation; a sub-node never
/// changed holds `Stamp::NONE`.
pub(crate) type SubNodeStamps = StampRecord<[AtomicBitsCell<Stamp>]>;

/// The slots before the parts': the state's, the error's and the newest of the two.
const BEFORE_PARTS: usize = 3;
/// The state stamp's slot.
const STATE: usize = 0;
/// The error stamp's slot.
const ERROR: usize = 1;
/// The newest stabilized stamp's slot.
const STABILIZED: usize = 2;

/// The record built with `N` stamp slots, `N` at least those `parts` needs.
fn sized<const N: usize>(parts: u8, stabilized: Stabilized) -> Arc<SubNodeStamps> {
    let stamps: [AtomicBitsCell<Stamp>; N] = std::array::from_fn(|_: usize| AtomicBitsCell::new(Stamp::NONE));
    let stabilized_kind: AtomicU32 = AtomicU32::new(stabilized.word());
    let stabilized_error: ArcCell<Failure> = ArcCell::new(stabilized.error);
    Arc::new(StampRecord {
        parts,
        stabilized: Mutex::new(()),
        stabilized_kind,
        stabilized_error,
        watchers: Mutex::new(None),
        stamps,
    })
}

impl SubNodeStamps {
    /// The record of a node with `parts` parts a crate gives it, none for most, stabilized `Pending` if it starts
    /// `pending` (spec §7.6).
    pub(crate) fn new(parts: u8, pending: bool) -> Arc<SubNodeStamps> {
        assert!(parts <= SubNode::PARTS, "lithia: a node has at most {} parts, not {parts}", SubNode::PARTS);
        let stabilized: Stabilized =
            Stabilized { kind: if pending { Stabilized::PENDING } else { Stabilized::READY }, error: None };
        // Built at the smallest of a few fixed sizes that holds every slot, so it unsizes into one `Arc`.
        match BEFORE_PARTS + usize::from(parts) {
            0..=4 => sized::<4>(parts, stabilized),
            5..=8 => sized::<8>(parts, stabilized),
            9..=16 => sized::<16>(parts, stabilized),
            17..=32 => sized::<32>(parts, stabilized),
            33..=48 => sized::<48>(parts, stabilized),
            _ => sized::<{ SubNode::PARTS as usize + BEFORE_PARTS }>(parts, stabilized),
        }
    }

    /// How many parts a crate gave the node.
    pub(crate) fn parts(&self) -> u8 {
        self.parts
    }

    /// The slot of `sub_node`'s stamp: the state's, the error's or a part's; none for another or a part it lacks.
    fn slot(&self, sub_node: SubNode) -> Option<&AtomicBitsCell<Stamp>> {
        match sub_node {
            SubNode::STATE => Some(&self.stamps[STATE]),
            SubNode::ERROR => Some(&self.stamps[ERROR]),
            _ => sub_node
                .part_index()
                .filter(|index: &u32| *index < u32::from(self.parts))
                .map(|index: u32| &self.stamps[BEFORE_PARTS + index as usize]),
        }
    }

    /// The newest stamp the state or the error stamp took, or `Stamp::NONE`.
    pub(crate) fn stabilized_stamp(&self) -> Stamp {
        self.stamps[STABILIZED].load(Ordering::Acquire)
    }

    /// The last change of `sub_node`, the state, the error or a part, or `Stamp::NONE`.
    pub(crate) fn stamp(&self, sub_node: SubNode) -> Stamp {
        self.slot(sub_node).map_or(Stamp::NONE, |slot: &AtomicBitsCell<Stamp>| slot.load(Ordering::Acquire))
    }

    /// Records `stamp` as the last change of the state or the error, `sub_node`, and as the newest stabilized stamp.
    pub(crate) fn set_state_or_error(&self, sub_node: SubNode, stamp: Stamp) {
        debug_assert!(sub_node.is_state_or_error(), "lithia: the state or the error");
        if let Some(slot) = self.slot(sub_node) {
            // A stabilization moves the state and error stamps under its lock, and an output's first emit the state
            // stamp under its host-node's write lock, each with a stamp taken there: the newer stays.
            slot.fetch_max(stamp, Ordering::Release);
            // After the stamp's own, rising as it does.
            self.stamps[STABILIZED].fetch_max(stamp, Ordering::Release);
        }
    }

    /// Records `stamp` as the last change of the part `sub_node`; every change of a part comes under the node's write
    /// lock with a stamp taken under it, so the slot only rises.
    pub(crate) fn set_part(&self, sub_node: SubNode, stamp: Stamp) {
        if let Some(slot) = self.slot(sub_node) {
            slot.store(stamp, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stabilization_under_way_is_never_found_stabilized_already_without_the_lock() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(0, false);
        assert!(versions.stabilized_already(Stabilized::READY, false));
        let stabilized: Stamp = versions.stabilize(|| {
            // Another stabilization's change lands while this one reads: its compare without the lock must take the
            // lock.
            assert!(!versions.stabilized_already(Stabilized::READY, false), "a stabilization under way is busy");
            assert_eq!(versions.last_stabilized_kind(), Stabilized::READY, "and readers still see what was stabilized");
            Some(Stabilized { kind: Stabilized::PENDING, error: None })
        });
        assert!(stabilized.is_some() && versions.stabilized_already(Stabilized::PENDING, false));
        assert_eq!(versions.stabilize(|| Some(Stabilized { kind: Stabilized::PENDING, error: None })), Stamp::NONE);
        assert!(
            versions.stabilized_already(Stabilized::PENDING, false),
            "an unchanged stabilization leaves it as it was"
        );
    }

    #[test]
    fn stamp_records_hold_every_stamp_in_one_allocation() {
        for parts in 0..=SubNode::PARTS {
            let versions: Arc<SubNodeStamps> = SubNodeStamps::new(parts, false);
            let needed: usize = BEFORE_PARTS + usize::from(parts);
            assert!(versions.stamps.len() >= needed, "{parts} parts");
            // At the smallest of a few sizes that holds them: a larger one costs every such node its memory.
            assert!(versions.stamps.len() <= needed * 2, "{parts} parts in {} slots", versions.stamps.len());
            let stamp: Stamp = crate::engine::graph::ids::next_stamp();
            for index in 0..parts {
                versions.set_part(SubNode::part(index), stamp);
            }
            versions.set_state_or_error(SubNode::ERROR, stamp);
            if let Some(last) = parts.checked_sub(1) {
                assert_eq!(versions.stamp(SubNode::part(last)), stamp);
            }
            assert_eq!(versions.stamp(SubNode::ERROR), stamp);
            // A part the node lacks has no stamp, and moves nothing.
            versions.set_part(SubNode::part_at(u32::from(parts)), stamp);
            assert_eq!(versions.stamp(SubNode::part_at(u32::from(parts))), Stamp::NONE);
            assert!(
                versions.stamps[needed..]
                    .iter()
                    .all(|slot: &AtomicBitsCell<Stamp>| { slot.load(Ordering::Relaxed) == Stamp::NONE })
            );
        }
    }

    #[test]
    fn a_release_hands_a_reader_only_changes_it_brings_or_the_reader_has_not_seen() {
        let (one, two, three): (Stamp, Stamp, Stamp) = (
            crate::engine::graph::ids::next_stamp(),
            crate::engine::graph::ids::next_stamp(),
            crate::engine::graph::ids::next_stamp(),
        );
        // The sub-node's change at `one`, not yet seen: handed over, though the release carries `two`.
        assert_eq!(change_for(one, one, two, Stamp::NONE), one);
        // Seen, and before what the release brings: nothing.
        assert_eq!(change_for(one, one, two, one), Stamp::NONE);
        assert_eq!(change_for(one, two, three, two), Stamp::NONE);
        // Seen, and one of the changes the release brings, as a poll's first emit is: handed over, to join the run.
        assert_eq!(change_for(two, one, three, two), two);
        assert_eq!(change_for(one, Stamp::NONE, two, one), one);
        // A later change of the sub-node is capped at the release's own.
        assert_eq!(change_for(three, one, two, three), two);
        // A release carrying nothing hands nothing.
        assert_eq!(change_for(one, one, Stamp::NONE, Stamp::NONE), Stamp::NONE);
        // The release's own change, seen by the last run: its reader's version may be newer than it, which settles the
        // reader's children.
        assert_eq!(change_for(one, one, one, one), one);
        assert_eq!(change_for(one, one, one, two), one);
    }

    #[test]
    fn a_change_of_listed_sub_nodes_reaches_their_readers_alone() {
        let output: SubNode = SubNode::part_at(4);
        let first: SubNodesChanged = SubNodesChanged::one(output).with(SubNode::STATE);
        assert!(first.contains(output) && first.contains(SubNode::STATE));
        assert!(!first.contains(SubNode::NODE) && !first.contains(SubNode::ERROR));
        assert_eq!(first.clone().with(output), first, "a sub-node listed once");
        let both: SubNodesChanged = first.union(SubNodesChanged::one(SubNode::NODE));
        assert_eq!(both, SubNodesChanged::Listed(smallvec::smallvec![SubNode::NODE, SubNode::STATE, output]));
        assert!(SubNodesChanged::Every.contains(SubNode::ERROR));
        assert_eq!(both.union(SubNodesChanged::Every), SubNodesChanged::Every);
    }

    /// A failure for the tests, at a site of its own.
    fn failure() -> Arc<Failure> {
        static HELD: crate::api::site::SupportHeldCounter = crate::api::site::SupportHeldCounter::new();
        let site: crate::Site = crate::Site::__new("sub_nodes.rs", 1, 1, "tests", || "tests", "", "", "", &HELD);
        Arc::new(Failure::new("failed", site))
    }

    #[test]
    fn a_state_stabilized_already_is_stabilized_again_only_where_an_error_may_differ() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(0, false);
        assert!(versions.stabilized_already(Stabilized::READY, false));
        assert!(!versions.stabilized_already(Stabilized::PENDING, false));
        versions.stabilize(|| Some(Stabilized { kind: Stabilized::GHOST, error: None }));
        assert!(
            versions.stabilized_already(Stabilized::GHOST, false)
                && !versions.stabilized_already(Stabilized::READY, false)
        );
        versions.stabilize(|| Some(Stabilized { kind: Stabilized::FAILED, error: Some(failure()) }));
        assert!(!versions.stabilized_already(Stabilized::FAILED, true), "an error may change while the kind stays");
        // Pending with the error kept: the kind stabilized, but an error now, or one stabilized then, takes the lock's
        // compare.
        versions.stabilize(|| Some(Stabilized { kind: Stabilized::PENDING, error: Some(failure()) }));
        assert!(!versions.stabilized_already(Stabilized::PENDING, true));
        assert!(
            !versions.stabilized_already(Stabilized::PENDING, false),
            "the stabilized error is cleared by stabilizing none"
        );
        versions.stabilize(|| Some(Stabilized { kind: Stabilized::PENDING, error: None }));
        assert!(versions.stabilized_already(Stabilized::PENDING, false));
    }

    #[test]
    fn the_state_and_error_stamps_move_apart() {
        let versions: Arc<SubNodeStamps> = SubNodeStamps::new(0, false);
        let error: Arc<Failure> = failure();
        let failed: Stamp =
            versions.stabilize(|| Some(Stabilized { kind: Stabilized::FAILED, error: Some(error.clone()) }));
        assert_eq!((versions.stamp(SubNode::STATE), versions.stamp(SubNode::ERROR)), (failed, failed));
        // A rerun keeps the error: the state alone moves.
        let pending: Stamp =
            versions.stabilize(|| Some(Stabilized { kind: Stabilized::PENDING, error: Some(error.clone()) }));
        assert_eq!((versions.stamp(SubNode::STATE), versions.stamp(SubNode::ERROR)), (pending, failed));
        assert_eq!(versions.stabilized_stamp(), pending);
        // Failing anew from `Failed`, with no `Pending` stabilized between: the error alone moves.
        versions.stabilize(|| Some(Stabilized { kind: Stabilized::FAILED, error: Some(error) }));
        let anew: Stamp = versions.stabilize(|| Some(Stabilized { kind: Stabilized::FAILED, error: Some(failure()) }));
        assert!(versions.stamp(SubNode::STATE) < anew);
        assert_eq!(versions.stamp(SubNode::ERROR), anew);
        // Neither moves the own value, which the record does not stamp.
        assert_eq!(versions.stamp(SubNode::NODE), Stamp::NONE);
    }
}
