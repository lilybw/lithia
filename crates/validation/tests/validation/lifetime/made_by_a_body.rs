// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes that a body makes, as it reruns or stops.

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::until;

use crate::common::bump;

/// Case AL: a body rebuilds its children on every run (spec §10.1).
#[lithia::test]
async fn case_al_a_body_rebuilds_its_children() {
    let outer: SourceHandle<u32> = node!(0);
    let other: SourceHandle<u32> = node!(0);
    let inner_runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    node!(|outer| {
        let _ = outer.get();
        node!(|other| {
            let _ = other.get();
            inner_runs.update(bump);
        });
    });
    lithia::flush().await;
    assert_eq!((*inner_runs.get(), lithia::testing::live_nodes().await), (1, base + 2));
    for value in 1..=3u32 {
        outer.set(value);
        lithia::flush().await;
    }
    // Each run created a new child, which ran once; the one before it was freed.
    assert_eq!((*inner_runs.get(), lithia::testing::live_nodes().await), (4, base + 2));
    other.set(1);
    lithia::flush().await;
    assert_eq!(*inner_runs.get(), 5); // only the current child reacts
}

/// Case AM: a child stored in another node's value outlives its creator's rerun (spec §10.1).
#[lithia::test]
async fn case_am_a_stored_child_outlives_the_rerun() {
    let other: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let tick: SourceHandle<u32> = node!(0);
    let slot: SourceHandle<Option<DerivedHandle<()>>> = node!(None);
    let maker: DerivedHandle<()> = node!(|tick| {
        if *tick.get() == 0 {
            slot.set(Some(node!(|other| {
                let _ = other.get();
                runs.update(bump);
            })));
        }
    });
    lithia::flush().await;
    assert_eq!((*runs.get(), lithia::testing::live_nodes().await), (1, base + 4));
    tick.set(1); // the rerun releases the child; the slot still holds it
    lithia::flush().await;
    other.set(1);
    lithia::flush().await;
    assert_eq!((*runs.get(), lithia::testing::live_nodes().await), (2, base + 4));
    slot.set(None);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    drop((tick, slot, maker));
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// Case AO: an idle child on its creator's parent runs exactly once per change (spec §10.1).
#[lithia::test]
async fn case_ao_an_idle_old_child_never_runs_again() {
    let a: SourceHandle<u32> = node!(0);
    let inner_runs: SourceHandle<u32> = node!(0);
    node!(|a| {
        let _ = a.get();
        node!(|a| {
            let _ = a.get();
            inner_runs.update(bump);
        });
    });
    lithia::flush().await;
    assert_eq!(*inner_runs.get(), 1);
    for value in 1..=5u32 {
        a.set(value);
        lithia::flush().await;
        assert_eq!(*inner_runs.get(), value + 1, "the old child was freed before its task existed");
    }
}

/// Case AQ: a write that supersedes an async block releases what the block created (spec §8, §10.1).
#[lithia::test]
async fn case_aq_a_superseding_write_releases_the_blocks_creations() {
    let started: SourceHandle<bool> = node!(false);
    let base: usize = lithia::testing::live_nodes().await;
    let block: SourceHandle<u32> = node!(async {
        node!(1u32); // held by the block's run
        started.set(true);
        std::future::pending::<u32>().await
    });
    until(|| *started.get()).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    block.set(5); // stops the block
    lithia::flush().await;
    assert_eq!((*block.get(), lithia::testing::live_nodes().await), (5, base + 1));
    drop(block);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
