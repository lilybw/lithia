// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A plain source node allocates what `lithia::__private::NODE_ALLOCATIONS` says, so the scaling benchmark's
//! baselines, built from it, keep a node's shape as the engine changes.

use lithia::SourceHandle;
use lithia_bench::measure::{ALLOCATOR, Allocator, allocations};
use lithia_bench::workloads::{self, current_thread, lithia_task};

#[global_allocator]
static GLOBAL: Allocator = ALLOCATOR;

#[test]
fn a_plain_source_allocates_what_node_allocations_says() {
    const WARM: u64 = 10;
    const NODES: u64 = 1_000;
    const COUNTS: u64 = 5;
    let (made, bytes): (u64, u64) = current_thread().block_on(lithia_task(async {
        let mut kept: Vec<SourceHandle<u64>> = Vec::with_capacity((WARM + COUNTS * NODES) as usize);
        kept.extend((0..WARM).map(workloads::source));
        // The lowest of a few counts: every thread is counted, and another can only add to one.
        let lowest: Option<(u64, u64)> = (0..COUNTS)
            .map(|count: u64| -> (u64, u64) {
                let first: u64 = WARM + count * NODES;
                allocations::start();
                kept.extend((first..first + NODES).map(workloads::source));
                allocations::stop()
            })
            .min();
        drop(kept);
        lowest.expect("a count was taken")
    }));
    let sizes: &[usize] = lithia::__private::NODE_ALLOCATIONS;
    let per_node: (f64, f64) = (made as f64 / NODES as f64, bytes as f64 / NODES as f64);
    assert_eq!(
        (made, bytes),
        (NODES * sizes.len() as u64, NODES * sizes.iter().sum::<usize>() as u64),
        "a plain source makes {} allocations of {} bytes in all, where NODE_ALLOCATIONS says {sizes:?}",
        per_node.0,
        per_node.1
    );
}
