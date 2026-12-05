// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case M: clamping through a memo: the pure node reruns, only the writer is cut (spec §7.4).

use lithia::{DerivedNode, SourceNode, node};

#[lithia::test]
async fn case_m_clamp_through_memo() {
    let x: SourceNode<i32> = node!(0);
    let doubled: DerivedNode<i32> = node!(|x| *x.get() * 2);
    let _clamp: DerivedNode<()> = node!(|doubled| if *doubled.get() > 20 {
        x.set(10);
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!((*x.get(), *doubled.get()), (10, 20)); // the pure node reruns; only the writer is cut
}
