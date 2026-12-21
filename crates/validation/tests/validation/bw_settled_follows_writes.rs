// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BW: `lithia::testing::settled` follows the subtree's writes (spec §11.3).

use std::time::Duration;

use lithia::{DerivedNode, SourceNode, node};

#[lithia::test]
async fn case_bw_settled_follows_writes() {
    let input: SourceNode<u32> = node!(0);
    let mirror: SourceNode<u32> = node!(0);
    let _writer: DerivedNode<()> = node!(|input| mirror.set(*input.get()));
    let slow: DerivedNode<u32> = node!(async |mirror| {
        let value: u32 = *mirror.get();
        tokio::time::sleep(Duration::from_millis(30)).await;
        value
    });
    lithia::testing::settled(&slow).await;
    input.set(5);
    lithia::testing::settled(&input).await; // `slow` is downstream of a node the writer writes
    assert_eq!(*slow.get(), 5);
}
