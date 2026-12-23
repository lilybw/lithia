// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AI: the motivating example: an effect needs no handle, and lives while its parent can change (spec §10.1).

use lithia::{SourceHandle, node};

use crate::common::bump;

#[lithia::test]
async fn case_ai_an_effect_needs_no_handle() {
    let printed: SourceHandle<u32> = node!(0);
    let parent: SourceHandle<i32> = node!(5);
    node!(|parent| {
        println!("Value is: {}", parent.get());
        printed.update(bump);
    });
    lithia::flush().await;
    parent.set(6);
    lithia::flush().await;
    assert_eq!(*printed.get(), 2);
}

// The same under a runtime lithia did not start.
#[tokio::test]
async fn case_ai_under_a_plain_tokio_runtime() {
    let printed: SourceHandle<u32> = node!(0);
    let parent: SourceHandle<i32> = node!(5);
    node!(|parent| {
        println!("Value is: {}", parent.get());
        printed.update(bump);
    });
    lithia::testing::settled(&parent).await;
    parent.set(6);
    lithia::testing::settled(&parent).await;
    assert_eq!(*printed.get(), 2);
}
