// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes as crates built on lithia name them: one sub-node, and a set of a node's parts (spec §7.6).
//! Part of each access module's surface: a change here renames every one that uses it.

/// One sub-node of a node: its own value, its state, its error, or one of its parts. A dependency on a
/// sub-node is an edge of its own, as a dependency on another node is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubNode(u32);

impl SubNode {
    /// A node's own value: what a dependency reads unless told otherwise.
    pub const NODE: SubNode = SubNode(0);

    /// A node's stabilized state: ready, pending, failed or ghost.
    pub const STATE: SubNode = SubNode(1);

    /// A node's stabilized error: on failing, on failing anew, on its next success.
    pub const ERROR: SubNode = SubNode(2);

    /// How many parts a crate's diff tells apart at most.
    pub const PARTS: u8 = 64;

    /// The part at `index`, which must be below `PARTS`: of a node a crate gives parts, a part of its value.
    /// `const SUM: SubNode = SubNode::part(0);`
    pub const fn part(index: u8) -> SubNode {
        assert!(index < SubNode::PARTS, "lithia: a part's index is below SubNode::PARTS");
        SubNode(SubNode::FIRST_PART + index as u32)
    }

    /// Whether it is the state or the error.
    pub const fn is_state_or_error(self) -> bool {
        self.0 == SubNode::STATE.0 || self.0 == SubNode::ERROR.0
    }
}

/// A set of a node's parts: those in which a new value differs from the old, as a crate's diff names them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SubNodeSet(u64);

impl SubNodeSet {
    /// No part.
    pub const EMPTY: SubNodeSet = SubNodeSet(0);

    /// This set with `part`, one of a node's parts, too.
    /// `const BOTH: SubNodeSet = SubNodeSet::EMPTY.with(SubNode::part(0)).with(SubNode::part(1));`
    pub const fn with(self, part: SubNode) -> SubNodeSet {
        assert!(part.0 >= SubNode::FIRST_PART, "lithia: a set of parts holds parts alone");
        SubNodeSet(self.0 | 1 << (part.0 - SubNode::FIRST_PART))
    }

    /// The parts in either set.
    pub const fn union(self, other: SubNodeSet) -> SubNodeSet {
        SubNodeSet(self.0 | other.0)
    }

    /// Whether `part` is in the set.
    pub const fn contains(self, part: SubNode) -> bool {
        part.0 >= SubNode::FIRST_PART && self.0 & 1 << (part.0 - SubNode::FIRST_PART) != 0
    }

    /// Whether the set has no part.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl From<SubNode> for SubNodeSet {
    fn from(part: SubNode) -> SubNodeSet {
        SubNodeSet::EMPTY.with(part)
    }
}

impl SubNode {
    /// The index of the first part: parts follow the own value, the state and the error.
    const FIRST_PART: u32 = 3;

    /// The part at `index` of any number: an output of a host-node, or a part a crate gives a node (spec §3.7).
    pub(crate) const fn part_at(index: u32) -> SubNode {
        SubNode(SubNode::FIRST_PART + index)
    }

    /// Its index among the node's parts, if it is a part.
    pub(crate) const fn part_index(self) -> Option<u32> {
        if self.0 >= SubNode::FIRST_PART && self.0 < SubNode::STATE_OF_OUTPUT {
            Some(self.0 - SubNode::FIRST_PART)
        } else {
            None
        }
    }

    /// Marks the state of the output whose index the other bits hold.
    const STATE_OF_OUTPUT: u32 = 1 << 30;

    /// Marks the error of the output whose index the other bits hold.
    const ERROR_OF_OUTPUT: u32 = 1 << 31;

    /// The state of the output at `output`, or the node's own (spec §3.7 rule 5).
    pub(crate) const fn state_of(output: Option<u32>) -> SubNode {
        match output {
            Some(index) => SubNode(SubNode::STATE_OF_OUTPUT | index),
            None => SubNode::STATE,
        }
    }

    /// The error of the output at `output`, or the node's own (spec §3.7 rule 5).
    pub(crate) const fn error_of(output: Option<u32>) -> SubNode {
        match output {
            Some(index) => SubNode(SubNode::ERROR_OF_OUTPUT | index),
            None => SubNode::ERROR,
        }
    }

    /// The value of the output at `output`, or the node's own.
    pub(crate) const fn value_of(output: Option<u32>) -> SubNode {
        match output {
            Some(index) => SubNode::part_at(index),
            None => SubNode::NODE,
        }
    }

    /// The output whose state or error it is, and which of the two, `STATE` or `ERROR`; none for any other sub-node.
    pub(crate) const fn state_or_error_of_output(self) -> Option<(u32, SubNode)> {
        if self.0 & SubNode::ERROR_OF_OUTPUT != 0 {
            Some((self.0 & !SubNode::ERROR_OF_OUTPUT, SubNode::ERROR))
        } else if self.0 & SubNode::STATE_OF_OUTPUT != 0 {
            Some((self.0 & !SubNode::STATE_OF_OUTPUT, SubNode::STATE))
        } else {
            None
        }
    }

    /// Whether it is the error of the node or of an output.
    #[inline]
    pub(crate) const fn is_an_error(self) -> bool {
        self.0 == SubNode::ERROR.0 || self.0 & SubNode::ERROR_OF_OUTPUT != 0
    }

    /// Whether it is a value, the node's own or a part, and no state or error.
    pub(crate) const fn is_a_value(self) -> bool {
        self.0 == SubNode::NODE.0 || self.part_index().is_some()
    }

    /// The output it is of, its value, state or error; none for a sub-node of the node itself (spec §9.2).
    pub(crate) const fn output(self) -> Option<u32> {
        match self.state_or_error_of_output() {
            Some((index, _)) => Some(index),
            None => self.part_index(),
        }
    }
}

impl SubNodeSet {
    /// The parts `0..count`, every part of a node with `count` of them.
    pub(crate) const fn first(count: u8) -> SubNodeSet {
        SubNodeSet(if count == 0 { 0 } else { u64::MAX >> (64 - count as u32) })
    }

    /// The parts in the set, lowest index first, in time linear in their number.
    pub(crate) fn iter(self) -> impl Iterator<Item = SubNode> {
        let mut bits: u64 = self.0;
        std::iter::from_fn(move || -> Option<SubNode> {
            (bits != 0).then(|| {
                let index: u32 = bits.trailing_zeros();
                bits &= bits - 1;
                SubNode::part_at(index)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_holds_the_parts_added_to_it_and_no_other() {
        let set: SubNodeSet = SubNodeSet::EMPTY.with(SubNode::part(3)).with(SubNode::part(63));
        for index in 0..SubNode::PARTS {
            assert_eq!(set.contains(SubNode::part(index)), index == 3 || index == 63, "part {index}");
        }
        assert!(!set.contains(SubNode::NODE) && !set.contains(SubNode::STATE) && !set.contains(SubNode::ERROR));
        // Adding one the set holds changes nothing.
        assert_eq!(set.with(SubNode::part(3)), set);
        assert_eq!(set.iter().collect::<Vec<SubNode>>(), vec![SubNode::part(3), SubNode::part(63)]);
    }

    #[test]
    fn parts_follow_the_own_value_the_state_and_the_error() {
        assert_eq!(SubNode::part(0).part_index(), Some(0));
        assert_eq!(SubNode::part_at(200).part_index(), Some(200));
        for sub_node in [SubNode::NODE, SubNode::STATE, SubNode::ERROR] {
            assert_eq!(sub_node.part_index(), None);
        }
        assert!(SubNode::STATE.is_state_or_error() && SubNode::ERROR.is_state_or_error());
        assert!(!SubNode::NODE.is_state_or_error() && !SubNode::part(0).is_state_or_error());
        assert!(SubNode::NODE < SubNode::STATE && SubNode::ERROR < SubNode::part(0));
    }

    #[test]
    fn an_outputs_value_state_and_error_are_three_sub_nodes_that_name_it() {
        for output in [0, 1, 200] {
            let output: Option<u32> = Some(output);
            let (value, state, error): (SubNode, SubNode, SubNode) =
                (SubNode::value_of(output), SubNode::state_of(output), SubNode::error_of(output));
            assert!(value < state && state < error);
            assert_eq!([value, state, error].map(SubNode::output), [output; 3]);
            assert_eq!([value, state, error].map(SubNode::part_index), [output, None, None]);
            assert_eq!(state.state_or_error_of_output(), output.map(|index: u32| (index, SubNode::STATE)));
            assert_eq!(error.state_or_error_of_output(), output.map(|index: u32| (index, SubNode::ERROR)));
        }
        let own: [SubNode; 3] = [SubNode::value_of(None), SubNode::state_of(None), SubNode::error_of(None)];
        assert_eq!(own, [SubNode::NODE, SubNode::STATE, SubNode::ERROR]);
        assert_eq!(own.map(SubNode::output), [None; 3]);
    }
}
