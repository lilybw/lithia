// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case B: diamond: the join runs once per change, never on one new parent and one old (spec §8).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_b_diamond() {
    let a: SourceHandle<i32> = node!(1);
    let b: DerivedHandle<i32> = node!(|a| *a.get() + 1);
    let c: DerivedHandle<i32> = node!(|a| *a.get() * 10);
    let runs: SourceHandle<u32> = node!(0);
    let d: DerivedHandle<i32> = node!(|b, c| {
        runs.update(|n: &u32| n + 1);
        *b.get() + *c.get()
    });
    lithia::flush().await;
    assert_eq!((*d.get(), *runs.get()), (12, 1));

    a.set(2);
    lithia::flush().await;
    assert_eq!((*d.get(), *runs.get()), (23, 2)); // one run per change, never 3 + 10 or 2 + 20
}
