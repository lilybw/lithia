// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case T: a refused writer releases its children, and reruns once its propagation window settles (spec §7.2, §7.4).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_t_cut_writer_releases_children() {
    let x: SourceHandle<i32> = node!(0);
    let y: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let clamp: DerivedHandle<bool> = node!(|doubled| {
        let over: bool = *doubled.get() > 20;
        if over {
            x.set(10);
        }
        over
    });
    let shown: DerivedHandle<i32> = node!(|clamp, y| *y.get());
    x.set(15);
    lithia::flush().await; // returns only because the refused `clamp` settles unchanged
    assert!(!*clamp.get()); // then it reran once the propagation window settled, on doubled = 20 (spec §7.4)
    y.set(1);
    lithia::flush().await;
    assert_eq!(*shown.get(), 1); // and `shown` still follows `y`
}
