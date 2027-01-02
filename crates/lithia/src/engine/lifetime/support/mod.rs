// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support: what keeps top-level nodes alive without a handle. Each node counts the support edges into
//! it from supported nodes, and is let go of as that count falls to zero (spec §10.1).

pub(crate) mod counts;
pub(crate) mod edges;
pub(crate) mod look;
#[cfg(test)]
mod tests;

/// Bits of a node's `flags` word. `SUPPORTED`, `BLOCKS` and a member's `BY_CREATOR` change only under the
/// scheduling lock of the node whose edges they count, those of a last emission only under the node's own.
pub(crate) mod flags {
    /// Supported: an anchor or a supported node holds it. A node is made so, and once it is not, it has ended (spec §10.1).
    pub(crate) const SUPPORTED: u32 = 1;
    /// It blocks its children: it has ended, and was scoped or blocked (spec §10.2).
    pub(crate) const BLOCKS: u32 = 2;
    /// Its creator holds it and is supported, which its edge count includes.
    pub(crate) const BY_CREATOR: u32 = 4;
    /// Nothing reaches it, but it is at work: support keeps it until its next emission (spec §10.1).
    pub(crate) const ENDS_WITH_NEXT_EMISSION: u32 = 8;
    /// Its last value, which it was marked for, is under way to its children, after which it ends (spec §10.1).
    pub(crate) const LAST_EMISSION_OUT: u32 = 16;
    /// Its edge count includes one of its own: an async source, made outside any body, until its block ends (spec §10.1).
    pub(crate) const CHANGES_ITSELF: u32 = 32;
    /// Its handles are being read to decide whether it ends: one that finds it so settles the node, which waits for its lock.
    pub(crate) const HANDLES_WATCHED: u32 = 64;
    /// A look for a handle went through it, so a node above may live by its handles; changed by one look at a time (spec §10.2).
    pub(crate) const LOOKED_THROUGH: u32 = 128;
}
