// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case C: clamping cycle: the write-back stops at the node it writes (spec §7.4).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_c_clamp_cycle() {
    let x: SourceHandle<i32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let _clamp: DerivedHandle<()> = node!(|x| {
        runs.update(|n: &u32| n + 1);
        if *x.get() > 10 {
            x.set(10);
        }
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!((*x.get(), *runs.get()), (10, 1)); // the write-back stops at x
}
