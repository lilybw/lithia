// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AQ: a write that supersedes an async block releases what the block created (spec §8, §10.1).

use lithia::{SourceHandle, node};
use lithia_test::until;

#[lithia::test]
async fn case_aq_a_superseding_write_releases_the_blocks_creations() {
    let started: SourceHandle<bool> = node!(false);
    let base: usize = lithia::testing::live_nodes().await;
    let block: SourceHandle<u32> = node!(async {
        node!(1u32); // held by the block's run
        started.set(true);
        std::future::pending::<u32>().await
    });
    until(|| *started.get()).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    block.set(5); // stops the block
    lithia::flush().await;
    assert_eq!((*block.get(), lithia::testing::live_nodes().await), (5, base + 1));
    drop(block);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
