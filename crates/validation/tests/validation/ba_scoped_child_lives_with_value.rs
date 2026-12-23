// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BA: a scoped child kept by its run's value lives exactly as long as that value (spec §10.2).

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::bump;

type Slot = Arc<Mutex<Option<DerivedHandle<()>>>>;

#[lithia::test]
async fn case_ba_a_scoped_child_lives_as_long_as_the_value() {
    let tick: SourceHandle<u32> = node!(0);
    let other: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let holder: DerivedHandle<Slot> = node!(|tick| {
        let _ = tick.get();
        Arc::new(Mutex::new(Some(
            node!(|other| {
                let _ = other.get();
                runs.update(bump);
            })
            .scoped(),
        )))
    }); // the run releases the child at once
    lithia::flush().await;
    other.set(1);
    lithia::flush().await;
    assert_eq!((*runs.get(), lithia::testing::live_nodes().await), (2, base + 2));
    let slot: Slot = (*holder.get()).clone();
    drop(slot.lock().unwrap().take());
    assert_eq!(lithia::testing::live_nodes().await, base + 1); // the value let go of it, so it is gone
    other.set(2);
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}
