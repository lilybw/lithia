// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support: what keeps top-level nodes alive without a handle. Each node counts the support edges into
//! it from supported nodes, and is let go of as that count falls to zero (spec §10.1).

pub(crate) mod counts;
pub(crate) mod edges;
pub(crate) mod marks;
pub(crate) mod rise;
#[cfg(test)]
mod tests;

/// Bits of a node's `flags` word. `SUPPORTED`, `BLOCKS` and a member's `BY_CREATOR` change only under the
/// scheduling lock of the node whose edges they count.
pub(crate) mod flags {
    /// Supported: an anchor or a supported node holds it (spec §10.1).
    pub(crate) const SUPPORTED: u32 = 1;
    /// It blocks its children: scoped or blocked, with no outside handle (spec §10.2).
    pub(crate) const BLOCKS: u32 = 2;
    /// Its creator holds it and is supported, which its edge count includes.
    pub(crate) const BY_CREATOR: u32 = 4;
    /// A crossing up of it left a node its edges reach behind: a cascade may be in flight below it.
    pub(crate) const INFLIGHT: u32 = 8;
}

/// Set in an anchor count while the rise from zero that set it is not done: an add onto it waits.
pub(crate) const RISING: usize = 1 << (usize::BITS - 1);
