// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CO: a keyed creation reclaims a node only if it reads the same sub-nodes of each parent, so a dependency
//! moved to another output of one host-node makes a new node, which reruns on the output it reads (spec §10.1).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_co_keyed_reclaim_by_read_masks() {
    let pair = node!((low, high) { emit { low: 1u32, high: 2u32 } });
    let use_low: SourceHandle<bool> = node!(true);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_low| {
        let source: SourceHandle<u32> = if *use_low.get() { pair.low.clone() } else { pair.high.clone() };
        Some(node!(|source| *source.get(), { key: 0u8 }))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_eq!(*first.get(), 1);
    use_low.set(false);
    lithia::flush().await;
    let second: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_ne!(first.id(), second.id(), "the node read another output, so it was made anew");
    assert_eq!(*second.get(), 2);
    pair.high.set(3);
    lithia::flush().await;
    assert_eq!(*second.get(), 3, "the new node reruns when the output it reads changes");
    drop(first);
}
