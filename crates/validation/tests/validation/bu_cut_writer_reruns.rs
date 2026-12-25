// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BU: a cut writer reruns once its propagation window has settled, leaving alone what it wrote (spec §7.4).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_bu_a_cut_writer_reruns() {
    let x: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let over: DerivedHandle<bool> = node!(|doubled| {
        let over: bool = *doubled.get() > 20;
        if over {
            x.set(10);
        }
        over
    });
    x.set(15);
    lithia::flush().await;
    // Cut on its own write, it reran on the settled 20, and is no longer over.
    assert_eq!((*x.get(), *doubled.get(), *over.get()), (10, 20, false));
}
