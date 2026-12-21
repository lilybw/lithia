// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Writes that cause little or no work below them: values a comparator discards, strings replaced in
//! place, and one node driven as fast as `flush` allows.

use super::{Node, source};
use lithia::{DerivedNode, SourceNode, node};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A node of `input` whose value `equals` keeps whatever is written below 10⁹: its runs publish nothing.
pub fn coarse(input: &SourceNode<u64>) -> DerivedNode<u64> {
    node!(|input| *input.get() / 1_000_000_000, { equals: lithia::eq })
}

/// A source holding `value` whose `equals` discards a write of the same value.
pub fn equal(value: u64) -> SourceNode<u64> {
    node!(value, { equals: lithia::eq })
}

/// An empty `String` source without a comparator, so every write replaces its value.
pub fn text() -> SourceNode<String> {
    node!(String::new(), { no_equals })
}

/// Writes `0..writes`, as text, to `text`: replaced strings are dropped inline.
pub fn write_strings(text: &SourceNode<String>, writes: u64) {
    for round in 0..writes {
        text.set(round.to_string());
    }
}

/// A source and one node doubling it, which counts its runs.
pub struct Driven {
    pub input: SourceNode<u64>,
    /// Runs of the node so far.
    pub runs: Arc<AtomicU64>,
    _view: Node,
}

impl Driven {
    /// A source holding 0 and its doubling node.
    pub fn new() -> Driven {
        let input: SourceNode<u64> = source(0);
        let runs: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
        let counter: Arc<AtomicU64> = runs.clone();
        let view: DerivedNode<u64> = node!(|input| {
            counter.fetch_add(1, Ordering::Relaxed);
            *input.get() * 2
        });
        Driven { input, runs, _view: view }
    }
}

impl Default for Driven {
    fn default() -> Driven {
        Driven::new()
    }
}
