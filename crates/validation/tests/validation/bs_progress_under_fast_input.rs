// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BS: an async node whose input outpaces its body still publishes (spec §7.3, §8).

use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_bs_progress_under_fast_input() {
    let input: SourceHandle<u32> = node!(0);
    let slow: DerivedHandle<u32> = node!(async |input| {
        let value: u32 = *input.get();
        tokio::time::sleep(Duration::from_millis(8)).await;
        value
    });
    let mut published: Vec<u32> = Vec::new();
    for value in 1..=40u32 {
        input.set(value);
        lithia::flush().await;
        tokio::time::sleep(Duration::from_millis(2)).await;
        published.push(*slow.get());
    }
    published.dedup();
    assert!(published.len() > 2, "{published:?}"); // a replacement run finishes before it is replaced
    lithia::testing::settled(&slow).await;
    assert_eq!(*slow.get(), 40);
}
