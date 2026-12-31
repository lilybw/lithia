// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Graphs on several runtimes, and one that shuts down.

use lithia::{DerivedHandle, SourceHandle, node};

/// Case AG: a graph spanning two runtimes (spec §11.3).
#[test]
fn case_ag_graph_across_runtimes() {
    let rt_a: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let rt_b: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let src: SourceHandle<i32> = rt_a.block_on(async { node!(1) });
    let doubled: DerivedHandle<i32> = rt_b.block_on(async { node!(|src| *src.get() * 2) });
    rt_a.block_on(async {
        src.set(5);
        lithia::flush().await; // waits for `doubled`, whose runs stay on rt_b (spec §11.3)
    });
    assert_eq!(*doubled.get(), 10);
}
