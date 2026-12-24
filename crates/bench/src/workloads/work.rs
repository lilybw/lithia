// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes doing fixed CPU work side by side: they measure how far lithia spreads independent runs over
//! its worker threads, against the overhead of scheduling them.

use super::Handle;
use crate::cases::{self, PARALLEL, WORK};
use crate::measure::{self, Stats};
use lithia::{SourceHandle, node};

/// `width` nodes reading `source`, the `k`-th doing `rounds` rounds of `cases::work` on `source + k`.
pub fn busy(source: &SourceHandle<u64>, width: u64, rounds: u64) -> Vec<Handle> {
    (0..width).map(|k: u64| -> Handle { node!(|source| cases::work(*source.get() + *k, *rounds)) }).collect()
}

/// Case `parallel`: a write to a source, then a read of the 64 nodes that each do 20 000 rounds of work on it.
pub async fn parallel_case() -> Stats {
    parallel(PARALLEL, WORK).await
}

/// A point of series `width` or `work`: `width` nodes that each do `rounds` of work on the source.
pub async fn parallel(width: u64, rounds: u64) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let nodes: Vec<Handle> = busy(&source, width, rounds);
    measure::asynchronous(
        "parallel",
        move |i: u64| -> u64 { cases::parallel_sum(i, width, rounds) },
        async |i: u64| -> u64 {
            source.set(i);
            lithia::flush().await;
            nodes.iter().fold(0, |sum: u64, node: &Handle| sum.wrapping_add(*node.get()))
        },
    )
    .await
}
