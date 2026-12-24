// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AJ: a writer keeps its target's watchers alive (spec §10.1).

use lithia::{SourceHandle, node};

#[lithia::test]
async fn case_aj_a_writer_keeps_its_targets_watcher_alive() {
    let seen: SourceHandle<i32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<i32> = node!(1);
    let x: SourceHandle<i32> = node!(0);
    node!(|a| x.set(*a.get() * 10)); // writes `x` while `a` is held
    node!(|x| seen.set(*x.get())); // `x`'s watcher, without a handle
    lithia::flush().await;
    assert_eq!(*seen.get(), 10);
    drop(x);
    assert_eq!(lithia::testing::live_nodes().await, base + 4); // nothing holds `x`, but its writer lives
    a.set(2);
    lithia::flush().await;
    assert_eq!(*seen.get(), 20);
    drop(a);
    assert_eq!(lithia::testing::live_nodes().await, base); // the writer goes, and the watcher with it
}
