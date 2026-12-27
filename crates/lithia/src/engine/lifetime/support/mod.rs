// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support: what keeps top-level nodes alive without a handle. Each node counts the support edges into
//! it from supported nodes; a loop that lost its last anchor is let go by a local trial deletion (spec §10.1).

pub(crate) mod counts;
pub(crate) mod edges;
pub(crate) mod marks;
pub(crate) mod rise;
#[cfg(test)]
mod tests;
pub(crate) mod trial;

/// Bits of a node's `flags` word. `SUPPORTED`, `BLOCKS` and a member's `BY_CREATOR` change only under the
/// scheduling lock of the node whose edges they count; the marks are set once and never cleared.
pub(crate) mod flags {
    /// Supported: an anchor reaches it (spec §10.1).
    pub(crate) const SUPPORTED: u32 = 1;
    /// It blocks its children: scoped or blocked, with no outside handle (spec §10.2).
    pub(crate) const BLOCKS: u32 = 2;
    /// Its creator holds it and is supported, which its edge count includes.
    pub(crate) const BY_CREATOR: u32 = 4;
    /// Downstream, by parent and creation edges, of a node a body may write.
    pub(crate) const DOWNSTREAM_OF_TARGET: u32 = 8;
    /// `DOWNSTREAM_OF_TARGET` has reached everything downstream of the node.
    pub(crate) const DOWNSTREAM_OF_TARGET_DONE: u32 = 16;
    /// Upstream, by parent and creation edges, of a body that may write.
    pub(crate) const UPSTREAM_OF_WRITER: u32 = 32;
    /// `UPSTREAM_OF_WRITER` has reached everything upstream of the node.
    pub(crate) const UPSTREAM_OF_WRITER_DONE: u32 = 64;
    /// A trial has claimed it: an increment flags the trial instead of crossing it.
    pub(crate) const CLAIMED: u32 = 128;
    /// Its creator let go of it and took back its edge under the creator's lock; it has yet to settle.
    pub(crate) const LOST_CREATOR: u32 = 256;
    /// A crossing up of it left a node its edges reach behind: a cascade may be in flight below it.
    pub(crate) const INFLIGHT: u32 = 512;
    /// It declined a run, as nothing held it any more: support never holds it again, so it is freed (spec §7.2).
    pub(crate) const DECLINED_A_RUN: u32 = 1024;
    /// Both marks: only such a node can lie on a support loop.
    pub(crate) const LOOPED: u32 = DOWNSTREAM_OF_TARGET | UPSTREAM_OF_WRITER;
}

/// Set in an anchor count while the rise from zero that set it is not done: an add onto it waits.
pub(crate) const RISING: usize = 1 << (usize::BITS - 1);

/// A claimed node's settling waited for its trial.
pub(crate) const OWED_SETTLE: u8 = 1;
/// A support count of a claimed node fell meanwhile.
pub(crate) const OWED_FALL: u8 = 2;
