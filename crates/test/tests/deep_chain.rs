// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A 20 000-node chain, built beside a live scoped node, in a binary of its own for its size: each node's
//! support is a count, so building stays linear, and letting go of it all never recurses.

use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn a_long_chain_propagates_and_drops_without_recursion() {
    let other: SourceHandle<u64> = node!(0);
    let _scoped: DerivedHandle<()> = node!(|other| {
        let _ = other.get();
    })
    .scoped();
    let source: SourceHandle<u64> = node!(0);
    let mut tail: DerivedHandle<u64> = node!(|source| *source.get() + 1);
    for _ in 0..20_000 {
        let previous: DerivedHandle<u64> = tail.clone();
        tail = node!(|previous| *previous.get() + 1);
    }
    lithia::flush().await;
    assert_eq!(*tail.get(), 20_001);
    source.set(10);
    lithia::flush().await;
    assert_eq!(*tail.get(), 20_011);
    let base: usize = lithia::testing::live_nodes().await;
    // Every node is top-level, so support holds the chain while `source` is held. Dropping the
    // head's handle lets go of all 20 002 nodes, one fall after another; they are freed
    // bottom-up, parents and settling through worklists, without recursion.
    drop(tail);
    assert_eq!(lithia::testing::live_nodes().await, base, "support still holds the chain");
    // The last anchor goes on a thread with a small stack: freeing 20 002 nodes recursively would overflow it.
    let runtime: tokio::runtime::Handle = tokio::runtime::Handle::current();
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
            drop(source);
        })
        .expect("a thread")
        .join()
        .expect("the chain is let go of without overflowing the stack");
    let freed: Result<(), tokio::time::error::Elapsed> = tokio::time::timeout(Duration::from_secs(15), async {
        while lithia::testing::live_nodes().await != base - 20_002 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(freed.is_ok(), "live nodes: {} of {}", lithia::testing::live_nodes().await, base - 20_002);
}
