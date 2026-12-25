// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Process-wide identities and the version clock (spec §5.1, §11.4 step 5).

use std::fmt;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::sync::atomic::Ordering;

use crate::engine::sync::Padded;

/// A value stored in an [`Atomic`] as its bits.
pub(crate) trait Bits: Copy {
    fn to_bits(self) -> u64;
    fn from_bits(bits: u64) -> Self;
}

/// A node's process-unique identity, as its handles' `id()` gives it; displays as its number ([spec §5.1]).
/// `let seen: HashSet<NodeId> = [count.id(), count.accessor().id()].into(); assert_eq!(seen.len(), 1);`
///
/// [spec §5.1]: https://lilybw.com/lithia/spec/#51-identity-and-site
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(NonZeroU64);

/// Process-unique propagation window identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PropagationWindowId(u64);

/// Process-unique identity of a scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ScopeId(u64);

/// A reading of the version clock; a later change carries a larger stamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Stamp(u64);

/// Counts a node's runs; the run whose id equals the node's count is the current one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RunId(u64);

/// What writer sets hold: a node, or the lineage of a node created in a run (spec §7.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct WriterId(u64);

/// Lineage ids carry the top bit, so they never equal a node's own id.
const LINEAGE: u64 = 1 << 63;

impl NodeId {
    /// The id's ordinal, for diagnostics.
    pub(crate) fn get(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for PropagationWindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for ScopeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Stamp {
    /// No change: older than every stamp the clock hands out.
    pub(crate) const NONE: Stamp = Stamp(0);

    /// Whether this is a stamp the clock handed out.
    pub(crate) fn is_some(self) -> bool {
        self.0 != 0
    }

    /// The clock's reading just before it handed this stamp out.
    pub(crate) fn before(self) -> Stamp {
        Stamp(self.0.saturating_sub(1))
    }
}

impl RunId {
    /// The count before a node's first run.
    pub(crate) const NONE: RunId = RunId(0);
    /// The id of a node's first run.
    #[cfg(all(test, not(lithia_loom)))]
    pub(crate) const FIRST: RunId = RunId(1);

    /// Whether this run is the one that starts next after `earlier`: nothing moved the node's run id between them.
    pub(crate) fn follows(self, earlier: RunId) -> bool {
        self.0 == earlier.0 + 1
    }
}

impl WriterId {
    /// A node writing under its own identity.
    pub(crate) fn node(id: NodeId) -> WriterId {
        WriterId(id.get())
    }

    /// The `n`-th lineage, for nodes created in runs (spec §7.4).
    pub(crate) fn lineage(n: u64) -> WriterId {
        WriterId(n | LINEAGE)
    }
}

impl Bits for Stamp {
    fn to_bits(self) -> u64 {
        self.0
    }
    fn from_bits(bits: u64) -> Stamp {
        Stamp(bits)
    }
}

impl Bits for RunId {
    fn to_bits(self) -> u64 {
        self.0
    }
    fn from_bits(bits: u64) -> RunId {
        RunId(bits)
    }
}

/// An atomic cell holding a stamp or run id.
/// `let version: Atomic<Stamp> = Atomic::new(Stamp::NONE);`
pub(crate) struct AtomicBitsCell<T: Bits>(crate::engine::sync::AtomicU64, PhantomData<T>);

impl<T: Bits> AtomicBitsCell<T> {
    pub(crate) fn new(value: T) -> AtomicBitsCell<T> {
        AtomicBitsCell(crate::engine::sync::AtomicU64::new(value.to_bits()), PhantomData)
    }

    pub(crate) fn load(&self, order: Ordering) -> T {
        T::from_bits(self.0.load(order))
    }

    pub(crate) fn store(&self, value: T, order: Ordering) {
        self.0.store(value.to_bits(), order);
    }

    /// Raises the value to `value` if it is larger; returns the previous value.
    pub(crate) fn fetch_max(&self, value: T, order: Ordering) -> T {
        T::from_bits(self.0.fetch_max(value.to_bits(), order))
    }
}

impl AtomicBitsCell<RunId> {
    /// Moves the count to the next run id and returns it.
    pub(crate) fn advance(&self, order: Ordering) -> RunId {
        RunId(self.0.fetch_add(1, order) + 1)
    }
}

// The clock and the two busiest counters each sit on lines of their own: every run reads the
// clock, and every publish, delivery and creation writes one of them. Id counters hand out unique
// values and synchronize nothing, so loom need not see them; it sees the clock.
#[allow(clippy::disallowed_types)]
static NEXT_NODE: Padded<std::sync::atomic::AtomicU64> = Padded(std::sync::atomic::AtomicU64::new(1));
#[allow(clippy::disallowed_types)]
static NEXT_PROPAGATION_WINDOW: Padded<std::sync::atomic::AtomicU64> = Padded(std::sync::atomic::AtomicU64::new(1));
#[allow(clippy::disallowed_types)]
static NEXT_SCOPE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
#[allow(clippy::disallowed_types)]
static NEXT_LINEAGE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
#[cfg(not(lithia_loom))]
#[allow(clippy::disallowed_types)]
static CLOCK: Padded<std::sync::atomic::AtomicU64> = Padded(std::sync::atomic::AtomicU64::new(1));
#[cfg(lithia_loom)]
loom::lazy_static! {
    static ref CLOCK: crate::engine::sync::AtomicU64 = crate::engine::sync::AtomicU64::new(1);
}

/// Allocates the next node id.
pub(crate) fn next_node_id() -> NodeId {
    // A node is larger than its parents and its creator (spec §5.1) by the counter's modification order alone: their
    // creations happen before this one, so their increments come first in it, whatever the ordering. That holds
    // only for one counter: ids handed out in blocks per thread would break it.
    let bits: u64 = NEXT_NODE.fetch_add(1, Ordering::Relaxed);
    NodeId(NonZeroU64::new(bits).expect("lithia: node ids start at 1"))
}

/// Allocates a new lineage's writer identity; never reused (spec §7.4).
pub(crate) fn next_lineage() -> WriterId {
    WriterId::lineage(NEXT_LINEAGE.fetch_add(1, Ordering::Relaxed))
}

/// Allocates the next propagation window id.
pub(crate) fn next_propagation_window_id() -> PropagationWindowId {
    PropagationWindowId(NEXT_PROPAGATION_WINDOW.fetch_add(1, Ordering::Relaxed))
}

/// Allocates the next scope id.
pub(crate) fn next_scope_id() -> ScopeId {
    ScopeId(NEXT_SCOPE.fetch_add(1, Ordering::Relaxed))
}

/// Takes a fresh stamp; callers publish their value first, then stamp it.
pub(crate) fn next_stamp() -> Stamp {
    Stamp(CLOCK.fetch_add(1, Ordering::SeqCst) + 1)
}

/// Reads the clock; a run reads it for `ran_at` before its body's first read.
pub(crate) fn now() -> Stamp {
    Stamp(CLOCK.load(Ordering::SeqCst))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lineages_never_equal_a_node_and_stamps_tell_none_apart() {
        for n in [1u64, 2, 5, 1 << 20] {
            let node: NodeId = NodeId(NonZeroU64::new(n).expect("nonzero"));
            assert_ne!(WriterId::lineage(n), WriterId::node(node));
        }
        assert!(!Stamp::NONE.is_some());
        assert!(next_stamp().is_some());
    }
}
