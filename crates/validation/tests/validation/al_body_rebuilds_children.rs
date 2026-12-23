// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AL: a body rebuilds its children on every run (spec §10.1).

use lithia::{SourceHandle, node};

use crate::common::bump;

#[lithia::test]
async fn case_al_a_body_rebuilds_its_children() {
    let outer: SourceHandle<u32> = node!(0);
    let other: SourceHandle<u32> = node!(0);
    let inner_runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    node!(|outer| {
        let _ = outer.get();
        node!(|other| {
            let _ = other.get();
            inner_runs.update(bump);
        });
    });
    lithia::flush().await;
    assert_eq!((*inner_runs.get(), lithia::testing::live_nodes().await), (1, base + 2));
    for value in 1..=3u32 {
        outer.set(value);
        lithia::flush().await;
    }
    // Each run created a new child, which ran once; the one before it was freed.
    assert_eq!((*inner_runs.get(), lithia::testing::live_nodes().await), (4, base + 2));
    other.set(1);
    lithia::flush().await;
    assert_eq!(*inner_runs.get(), 5); // only the current child reacts
}
