// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AS: a two-way binding of `move` bodies holds itself, until one of its nodes is disposed of (spec §10.1, §10.4).

use lithia::{SourceHandle, node};

#[lithia::test]
async fn case_as_move_bodies_take_internal_handles() {
    let seen: SourceHandle<i32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<i32> = node!(0, { equals: lithia::eq });
    let b: SourceHandle<i32> = node!(0, { equals: lithia::eq });
    let (from_a, to_b): (SourceHandle<i32>, SourceHandle<i32>) = (a.clone(), b.clone());
    node!(move |from_a| to_b.set(*from_a.get()));
    let (from_b, to_a): (SourceHandle<i32>, SourceHandle<i32>) = (b.clone(), a.clone());
    node!(move |from_b| to_a.set(*from_b.get()));
    lithia::flush().await;
    a.set(3);
    lithia::flush().await;
    assert_eq!(*b.get(), 3);
    b.set(4);
    lithia::flush().await;
    assert_eq!(*a.get(), 4);
    drop(b);
    assert_eq!(lithia::testing::live_nodes().await, base + 4); // each node of the cycle holds the next
    lithia::dispose(&a);
    drop(a);
    assert_eq!(lithia::testing::live_nodes().await, base);

    // A `move` body that takes the only handle to `b` keeps `b`'s watcher alive.
    let a: SourceHandle<i32> = node!(1);
    let b: SourceHandle<i32> = node!(0);
    node!(|b| seen.set(*b.get()));
    let from_a: SourceHandle<i32> = a.clone();
    node!(move |from_a| b.set(*from_a.get() * 2)); // takes the only handle to `b`
    lithia::flush().await;
    a.set(3);
    lithia::flush().await;
    assert_eq!((*seen.get(), lithia::testing::live_nodes().await), (6, base + 4));
    drop(a);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
