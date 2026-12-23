// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BJ: a key outside any body has nothing to reclaim; the node is created as usual (spec §10.1, §12).

use lithia::{SourceHandle, node};
use tracing::Level;

#[lithia::test]
async fn case_bj_a_key_outside_a_body() {
    let _ = lithia_test::events();
    let base: usize = lithia::testing::live_nodes().await;
    let made: Vec<SourceHandle<u32>> = (0..2).map(|_| node!(7u32, { key: 1u8 })).collect();
    made[0].set(8);
    assert_eq!((*made[0].get(), *made[1].get()), (8, 7));
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    assert!(lithia_test::reported(Level::DEBUG, &["outside a body", concat!(file!(), ":")]));
}
