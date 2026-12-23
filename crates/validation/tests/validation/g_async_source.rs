// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case G: async source node: `init` while pending, and a write that supersedes the block (spec §8).

use std::time::Duration;

use lithia::{SourceHandle, State, node};

#[lithia::test]
async fn case_g_async_source() {
    let user: SourceHandle<String> = node!(
        async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            "loaded".to_string()
        },
        { init: "guest".to_string() },
    );
    assert!(user.node.state().get() == State::Pending);
    assert_eq!(user.get().as_str(), "guest"); // initial value while pending
    lithia::testing::settled(&user).await;
    assert_eq!(user.get().as_str(), "loaded");

    let slow: SourceHandle<u32> = node!(async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        1
    });
    slow.set(2); // supersedes the pending block, which is aborted
    lithia::testing::settled(&slow).await;
    assert_eq!(*slow.get(), 2);
}
