// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BQ: an anchor's return holds again what support let go of while something kept it alive (spec §10.1).

use std::sync::{Arc, Mutex};

use lithia::{Accessor, DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_bq_an_anchor_returns() {
    let go: SourceHandle<u32> = node!(0);
    let slot: Arc<Mutex<Option<Accessor<u32>>>> = Arc::new(Mutex::new(None));
    let base: usize = lithia::testing::live_nodes().await;
    let p: SourceHandle<u32> = node!(1);
    let d: DerivedHandle<u32> = node!(|p| *p.get());
    let e: DerivedHandle<()> = node!(|d| {
        let _ = d.get();
    });
    // `w`'s body keeps `d` and `e` alive without anchoring them, and can hand out `d` again.
    let w: DerivedHandle<()> = node!(|go| {
        if *go.get() > 0 {
            *slot.lock().unwrap() = Some(d.accessor());
        }
        let _ = e.get();
    })
    .scoped();
    lithia::flush().await;
    drop((e, d, p)); // support lets go of `d` and `e`
    go.set(1); // `d` is an anchor again: support holds `d` and `e` again
    lithia::flush().await;
    drop(w);
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    slot.lock().unwrap().take();
    assert_eq!(lithia::testing::live_nodes().await, base);
}
