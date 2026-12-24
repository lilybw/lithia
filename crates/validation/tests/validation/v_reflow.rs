// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case V: reflow reruns children on an equal value (spec §3.5).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_v_reflow() {
    let a: SourceHandle<i32> = node!(1, { equals: lithia::eq });
    let runs: SourceHandle<u32> = node!(0);
    let _child: DerivedHandle<()> = node!(|a| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    a.set(1); // equal, so nothing propagates
    lithia::flush().await;
    assert_eq!(*runs.get(), 1);
    lithia::reflow(&a); // raises the version: the child reruns on the same value
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}
