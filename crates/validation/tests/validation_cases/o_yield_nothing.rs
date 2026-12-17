// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case O: a run that yields nothing keeps the latest item (spec §3.6).

use lithia::{DerivedNode, SourceNode, Status, node};

#[lithia::test]
async fn case_o_yield_nothing() {
    let on: SourceNode<bool> = node!(true);
    let last: DerivedNode<u32> = node!(
        |on| {
            if *on.get() {
                yield 7;
            }
        },
        { init: 1 },
    );
    lithia::test::settled(&last).await;
    assert_eq!(*last.get(), 7);

    on.set(false); // this run yields nothing
    lithia::test::settled(&last).await;
    assert_eq!(*last.get(), 7); // the latest item stays
    assert!(matches!(lithia::status(&last), Status::Ready));
}
