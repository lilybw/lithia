// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What lithion reaches of lithia: ports on a node's options, applied through `node!`'s hidden
//! `__layer` option (spec §7.6, Access). Not lithia's API: renamed whenever this surface changes.

pub use crate::access::ports::{Port, PortSet};
pub use crate::options::Options;

/// What tells a node's ports apart: the ports in which a new value differs from the old.
pub type Diff<K> = fn(&K, &K) -> PortSet;

/// Gives a node `count` value ports, told apart by `diff`, which takes the place of its comparator.
/// `node!((0, 0), __layer = |o: Options<(u32, u32)>| lithia_access::ports(o, 2, pair_diff))`
#[inline]
pub fn ports<K: 'static>(options: Options<K>, count: u8, diff: Diff<K>) -> Options<K> {
    options.ports(count, diff)
}

/// Reads only `reads[i]` of the `i`-th dependency, ignored for one without ports; the reserved ports read its status.
/// `node!(|pair| pair.get().0, __layer = |o: Options<u32>| lithia_access::reads(o, &[Port::value(0).into()]))`
#[inline]
pub fn reads<K>(options: Options<K>, reads: &[PortSet]) -> Options<K> {
    options.reads(reads)
}
