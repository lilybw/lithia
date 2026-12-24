// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AK: a reader keeps nothing alive (spec §10.1).

use lithia::{SourceHandle, node};

#[lithia::test]
async fn case_ak_a_reader_keeps_nothing_alive() {
    let clock: SourceHandle<u64> = node!(0);
    let seen: SourceHandle<i32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    {
        let temp: SourceHandle<i32> = node!(20);
        node!(|clock| println!("{} at {}", temp.get(), clock.get())); // only reads `temp`
        node!(|temp| seen.set(*temp.get())); // `temp`'s other watcher
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, base + 3);
    }
    // The reader still holds `temp`, but gives its watcher nothing.
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    clock.set(1);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}
