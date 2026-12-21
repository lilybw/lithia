// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes as crates built on lithia name them: one sub-node, state or error stamp, and a set (spec §7.6).
//! Part of each access module's surface: a change here renames every one that uses it.

/// One sub-node of a node, by its index, or the node's state stamp or error stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubNode(u8);

impl SubNode {
    /// How many sub-nodes a node may have at most; the indices above them are its state and error stamps.
    pub const VALUES: u8 = 62;

    /// The state a node's children were last told: ready, pending, failed or ghost.
    pub const STATE: SubNode = SubNode(62);

    /// The error a node's children were last told: on failing, on failing anew, on its next success.
    pub const ERROR: SubNode = SubNode(63);

    /// The sub-node at `index`, which must be below `VALUES`.
    /// `const SUM: SubNode = SubNode::value(0);`
    pub const fn value(index: u8) -> SubNode {
        assert!(index < SubNode::VALUES, "lithia: a sub-node's index is below SubNode::VALUES");
        SubNode(index)
    }

    /// Its index: a sub-node's own, or the state and error stamps' 62 and 63.
    pub const fn index(self) -> u8 {
        self.0
    }

    /// Whether it is the state stamp or the error stamp.
    pub const fn is_state_or_error(self) -> bool {
        self.0 >= SubNode::VALUES
    }
}

/// A set of sub-nodes: those a node reads of a parent, or those in which a new value differs from the old.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SubNodeSet(u64);

impl SubNodeSet {
    /// No sub-node.
    pub const EMPTY: SubNodeSet = SubNodeSet(0);

    /// Every sub-node, of a node with any number of them: what a dependency reads unless told otherwise.
    pub const VALUES: SubNodeSet = SubNodeSet::values(SubNode::VALUES);

    /// The state stamp and the error stamp.
    pub const STATE_AND_ERROR: SubNodeSet = SubNodeSet::EMPTY.with(SubNode::STATE).with(SubNode::ERROR);

    /// The sub-nodes `0..count`, every sub-node of a node with `count` of them.
    /// `const ALL: SubNodeSet = SubNodeSet::values(3);`
    pub const fn values(count: u8) -> SubNodeSet {
        assert!(count <= SubNode::VALUES, "lithia: a node has at most SubNode::VALUES sub-nodes");
        SubNodeSet(if count == 0 { 0 } else { u64::MAX >> (64 - count as u32) })
    }

    /// This set with `sub_node` too.
    /// `const SUM_AND_STATE: SubNodeSet = SubNodeSet::EMPTY.with(SubNode::value(0)).with(SubNode::STATE);`
    pub const fn with(self, sub_node: SubNode) -> SubNodeSet {
        SubNodeSet(self.0 | 1 << sub_node.0)
    }

    /// The sub-nodes in either set.
    pub const fn union(self, other: SubNodeSet) -> SubNodeSet {
        SubNodeSet(self.0 | other.0)
    }

    /// Whether `sub_node` is in the set.
    pub const fn contains(self, sub_node: SubNode) -> bool {
        self.0 & 1 << sub_node.0 != 0
    }

    /// Whether the set has no sub-node.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl From<SubNode> for SubNodeSet {
    fn from(sub_node: SubNode) -> SubNodeSet {
        SubNodeSet::EMPTY.with(sub_node)
    }
}

impl SubNodeSet {
    /// Every sub-node, and the state and error stamps: what a comparator without sub-nodes reports for a changed value.
    pub(crate) const ALL: SubNodeSet = SubNodeSet(u64::MAX);

    /// The sub-nodes in both sets.
    pub(crate) const fn intersection(self, other: SubNodeSet) -> SubNodeSet {
        SubNodeSet(self.0 & other.0)
    }

    /// Its sub-nodes, lowest index first, in time linear in their number.
    pub(crate) fn iter(self) -> impl Iterator<Item = SubNode> {
        let mut bits: u64 = self.0;
        std::iter::from_fn(move || -> Option<SubNode> {
            (bits != 0).then(|| {
                let index: u32 = bits.trailing_zeros();
                bits &= bits - 1;
                SubNode(index as u8)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_holds_the_sub_nodes_added_to_it_and_no_other() {
        let set: SubNodeSet = SubNodeSet::EMPTY.with(SubNode::value(3)).with(SubNode::value(40)).with(SubNode::STATE);
        for index in 0..SubNode::VALUES {
            assert_eq!(set.contains(SubNode::value(index)), index == 3 || index == 40, "sub-node {index}");
        }
        assert!(set.contains(SubNode::STATE) && !set.contains(SubNode::ERROR));
        // Adding one the set holds changes nothing.
        assert_eq!(set.with(SubNode::value(3)), set);
        assert!(set.with(SubNode::value(3)).contains(SubNode::value(3)));
    }
}
