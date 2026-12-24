// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What lita reaches of lithia: sub-nodes on a node's options, applied through `node!`'s hidden
//! `__layer` option (spec §7.6, Access). Not lithia's API: renamed whenever this surface changes.

pub use crate::access::sub_nodes::{SubNode, SubNodeSet};
pub use crate::options::Options;

/// What tells a node's parts apart: the parts in which a new value differs from the old, none if equal.
pub type Diff<K> = fn(&K, &K) -> SubNodeSet;

/// Gives a node `count` parts of its value, told apart by `diff`, which takes the place of its comparator.
/// `node!((0, 0), { __layer: |o: Options<(u32, u32)>| lithia_access::sub_nodes(o, 2, pair_diff) })`
#[inline]
pub fn sub_nodes<K: 'static>(options: Options<K>, count: u8, diff: Diff<K>) -> Options<K> {
    options.sub_nodes(count, diff)
}

/// Reads the sub-nodes `reads[i]` names of the `i`-th dependency, each an edge of its own; its own value where it
/// names none, and that value for a part of a node without parts.
/// `node!(|pair| pair.get().0, { __layer: |o: Options<u32>| lithia_access::reads(o, &[&[SubNode::part(0)]]) })`
#[inline]
pub fn reads<K>(options: Options<K>, reads: &[&[SubNode]]) -> Options<K> {
    options.reads(reads)
}
