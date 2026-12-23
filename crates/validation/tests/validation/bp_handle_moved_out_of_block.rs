// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BP: a handle a `move` block moves out counts as an outside handle once the block has ended (spec §4.2).

use lithia::{DerivedHandle, SourceHandle, node};
use tokio::sync::oneshot;

#[lithia::test]
async fn case_bp_a_handle_moved_out_of_a_block() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(t);
    });
    let moved: SourceHandle<u32> = rx.await.unwrap();
    let watcher: DerivedHandle<()> = node!(|moved| seen.set(*moved.get()));
    lithia::flush().await;
    drop((block, watcher)); // `moved` anchors `t`, so support keeps the watcher
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    moved.set(4);
    lithia::flush().await;
    assert_eq!(*seen.get(), 4);
    drop(moved);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
