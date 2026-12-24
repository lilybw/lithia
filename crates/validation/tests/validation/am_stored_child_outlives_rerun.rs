// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AM: a child stored in another node's value outlives its creator's rerun (spec §10.1).

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::bump;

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
