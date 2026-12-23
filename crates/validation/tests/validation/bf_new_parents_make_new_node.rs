// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BF: a keyed node is reclaimed only with the same parents; otherwise a new one is created (spec §10.1).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_bf_new_parents_make_a_new_node() {
    let a: SourceHandle<u32> = node!(1);
    let b: SourceHandle<u32> = node!(10);
    let use_a: SourceHandle<bool> = node!(true);
    let base: usize = lithia::testing::live_nodes().await;
    let made: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_a| {
        let dep: SourceHandle<u32> = if *use_a.get() { a.clone() } else { b.clone() };
        Some(node!(|dep| *dep.get(), { key: 0u8 }))
    });
    let current = || -> DerivedHandle<u32> { (*made.get()).clone().expect("made") };
    lithia::flush().await;
    let first: DerivedHandle<u32> = current();
    assert_eq!(*first.get(), 1);
    use_a.set(false);
    lithia::flush().await;
    assert_eq!(*current().get(), 10);
    // The old node was not reclaimed: it keeps following `a` only while `first` holds it.
    a.set(2);
    lithia::flush().await;
    assert_eq!((*first.get(), *current().get()), (2, 10));
    drop(first);
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}
