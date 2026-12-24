// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BC: a plain source node and an async source block behave alike (spec §8, §10.1).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_bc_both_kinds_of_source_alike() {
    let seen: SourceHandle<u32> = node!(0);
    let tick: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    node!(1u32);
    node!(async { 1u32 });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base, "discarded at the top level, both are freed");
    {
        let plain: SourceHandle<u32> = node!(2);
        let block: SourceHandle<u32> = node!(async { 3u32 });
        node!(|plain| seen.set(*plain.get()));
        node!(|block| seen.set(*block.get()));
        lithia::testing::settled(&block).await;
        assert_eq!(lithia::testing::live_nodes().await, base + 4);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "their handles gone, both free their watchers");
    let creator: DerivedHandle<()> = node!(|tick| {
        let _ = tick.get();
        node!(4u32);
        node!(async { 5u32 });
    });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "created in a body, both are held");
    tick.set(1);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "until the creator's next run is decided");
    lithia::dispose(&creator);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
