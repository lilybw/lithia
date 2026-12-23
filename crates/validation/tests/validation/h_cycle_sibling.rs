// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case H: sibling of a write cycle: it ends on the clamped value (spec §7.4, §8).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_h_cycle_sibling() {
    let x: SourceHandle<i32> = node!(0);
    let _clamp: DerivedHandle<()> = node!(|x| if *x.get() > 10 {
        x.set(10);
    });
    let shown: DerivedHandle<i32> = node!(|x| *x.get());
    x.set(15);
    lithia::flush().await;
    assert_eq!(*shown.get(), 10); // the sibling's final value is the clamped one; it may briefly see 15 first
}
