// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case J: an effect lives while its parent can change (spec §10.1).

use lithia::{SourceHandle, node};

#[lithia::test]
async fn case_j_an_effect_lives_while_its_parent_can_change() {
    let count: SourceHandle<i32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    node!(|count| runs.update(|n: &u32| n + 1)); // lives while `count` is held
    let base: usize = lithia::testing::live_nodes().await;
    {
        let local: SourceHandle<i32> = node!(0);
        node!(|local| runs.update(|n: &u32| n + 1)); // writing `runs` does not keep it alive
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, base + 2);
    } // `local` drops here, and its effect is freed with it
    assert_eq!(lithia::testing::live_nodes().await, base);
    count.set(1);
    lithia::flush().await;
    assert_eq!(*runs.get(), 3);
}
