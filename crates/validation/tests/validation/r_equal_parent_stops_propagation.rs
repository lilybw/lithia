// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case R: an equal parent stops propagation (spec §7.2).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_r_equal_parent_stops_propagation() {
    let a: SourceHandle<i32> = node!(1);
    let parity: DerivedHandle<i32> = node!(|a| *a.get() % 2, { equals: lithia::eq });
    let runs: SourceHandle<u32> = node!(0);
    let _e: DerivedHandle<()> = node!(|parity| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    a.set(3); // parity stays 1
    lithia::flush().await;
    assert_eq!(*runs.get(), 1); // `_e` was released as unchanged
}
