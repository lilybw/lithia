// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CT: an async block that emits its node's own value is a feed of it: each emit is an item, `Ready` at the first
//! while the block goes on, and only a write from outside stops the block (spec §3.6, §8).

use lithia::{Changes, SourceHandle, State, StateReader, node};
use tokio::sync::mpsc;

#[lithia::test]
async fn case_ct_block_feeds_its_own_node() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let level: SourceHandle<u32> = node!(async move {
        while let Some(x) = rx.recv().await {
            emit { node: x }
        }
    });
    assert!(level.node.state().get() == State::Pending); // nothing emitted yet
    let mut updates: Changes<u32> = level.changes();
    assert_eq!(updates.next().await.map(|value: lithia::Ref<u32>| *value), Some(0));
    let mut states: StateReader = level.node.state();
    for x in [3, 5, 8] {
        tx.send(x).unwrap();
        assert_eq!(updates.next().await.map(|value: lithia::Ref<u32>| *value), Some(x)); // its emits do not stop it
        // `Ready` from the first emit on, once its poll has released it (spec §3.4).
        while level.node.state().get() != State::Ready {
            states.next().await;
        }
    }
    level.set(100); // a write from outside does, and its receiver goes with it
    tx.closed().await;
    lithia::testing::settled(&level).await;
    assert_eq!(*level.get(), 100);
    assert!(tx.send(9).is_err());
}
