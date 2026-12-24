// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case I: returning a derived node: the node keeps its parents alive (spec §10.1).

use lithia::{DerivedHandle, SourceHandle, State, node};

fn counter() -> DerivedHandle<i32> {
    let c: SourceHandle<i32> = node!(0);
    node!(|c| *c.get() + 1)
}

#[lithia::test]
async fn case_i_returned_memo() {
    let m: DerivedHandle<i32> = counter();
    lithia::flush().await;
    assert_eq!(*m.get(), 1);
    assert!(m.node.state().get() == State::Ready); // `c` lives as long as `m` holds it
}
