// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BP: a handle a `move` block moves out counts as an outside handle once the block has ended (spec §4.2).

use lithia::{DerivedNode, SourceNode, node};
use tokio::sync::oneshot;

#[lithia::test]
async fn case_bp_a_handle_moved_out_of_a_block() {
    let seen: SourceNode<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let (tx, rx): (oneshot::Sender<SourceNode<u32>>, oneshot::Receiver<SourceNode<u32>>) = oneshot::channel();
    let t: SourceNode<u32> = node!(3);
    let block: SourceNode<()> = node!(async move {
        let _ = tx.send(t);
    });
    let moved: SourceNode<u32> = rx.await.unwrap();
    let watcher: DerivedNode<()> = node!(|moved| seen.set(*moved.get()));
    lithia::flush().await;
    drop((block, watcher)); // `moved` anchors `t`, so support keeps the watcher
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    moved.set(4);
    lithia::flush().await;
    assert_eq!(*seen.get(), 4);
    drop(moved);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
