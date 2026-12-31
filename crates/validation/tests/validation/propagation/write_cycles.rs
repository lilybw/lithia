// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case Q: a cut scoped to its item (spec §7.4).

use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_q_cut_scoped_to_its_item() {
    let feed = node!((tick) async {
        for i in 1..=2u32 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            emit { tick: i };
        }
    });
    let tick: SourceHandle<u32> = feed.tick.clone();
    let prefs: SourceHandle<u32> = node!(0);
    let audit: SourceHandle<u32> = node!(0);
    let login: DerivedHandle<u32> = node!(|tick, prefs| {
        if *tick.get() == 1 {
            audit.set(1);
        } // writes on item 1 only
        *prefs.get()
    });
    let _sync: DerivedHandle<()> = node!(|login, tick| if *tick.get() == 2 {
        prefs.set(42);
    });
    lithia::testing::settled(&feed).await;
    assert_eq!(*login.get(), 42); // item 2's propagation window inherits tick's empty writer set, not item 1's
}
