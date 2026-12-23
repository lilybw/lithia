// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case K: generator body: the last item always lands, and a rerun replaces the generator (spec §3.6, §8).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_k_generator() {
    let count_to: SourceHandle<u32> = node!(3);
    let tick: DerivedHandle<u32> = node!(|count_to| {
        for i in 1..=*count_to.get() {
            yield i;
        }
    });
    let seen: SourceHandle<Vec<u32>> = node!(Vec::new());
    let _log: DerivedHandle<()> = node!(|tick| {
        let t: u32 = *tick.get();
        seen.update(|old: &Vec<u32>| {
            let mut v: Vec<u32> = old.clone();
            v.push(t);
            v
        });
    });
    lithia::testing::settled(&tick).await; // waits for the generator to end
    assert_eq!(*tick.get(), 3);
    assert_eq!(seen.get().last(), Some(&3)); // a slow child may skip items, but the last one always lands

    count_to.set(2);
    lithia::testing::settled(&tick).await;
    assert_eq!(*tick.get(), 2); // the rerun replaced the generator
}
