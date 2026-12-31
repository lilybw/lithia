// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Writes put off on purpose.

use lithia::{Changes, DerivedHandle, SourceHandle, node};

/// Case X: defer feeds a value back on purpose (spec §6.3).
#[lithia::test]
async fn case_x_defer_feeds_back_on_purpose() {
    let x: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let _bump: DerivedHandle<()> = node!(|x| {
        runs.update(|n: &u32| n + 1);
        if *x.get() == 0 {
            let later: SourceHandle<u32> = x.clone();
            lithia::defer(move || later.set(1)); // runs after this window settles, in a fresh one (spec §6.3)
        }
    });
    let mut seen: Changes<u32> = runs.changes();
    while let Some(n) = seen.next().await {
        if *n == 2 {
            break;
        } // `_bump` reran: a deferred write is not cut; a cut would time out
    }
    assert_eq!(*x.get(), 1);
}
