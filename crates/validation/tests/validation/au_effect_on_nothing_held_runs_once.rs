// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AU: an effect whose parents nobody holds runs once, on their last value, and is culled (spec §10.1).

use lithia::{SourceHandle, node};
use lithia_test::until;

fn apply_once(cfg: u32, applied: &SourceHandle<u32>) {
    let applied: SourceHandle<u32> = applied.clone();
    let c: SourceHandle<u32> = node!(0);
    node!(|c| applied.set(*c.get()));
    c.set(cfg);
}

#[lithia::test]
async fn case_au_an_effect_on_nothing_held_sees_the_last_write() {
    let applied: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    apply_once(7, &applied);
    until(|| *applied.get() == 7).await;
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base);
}
