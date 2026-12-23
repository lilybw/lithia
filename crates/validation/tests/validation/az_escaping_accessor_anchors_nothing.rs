// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AZ: an `Accessor` to a plain source node anchors nothing (spec §10.1).

use lithia::{Accessor, SourceHandle, node};

#[lithia::test]
async fn case_az_an_escaping_accessor_anchors_nothing() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let view: Accessor<u32> = {
        let local: SourceHandle<u32> = node!(5);
        node!(|local| seen.set(*local.get()));
        lithia::flush().await;
        local.accessor()
    };
    assert_eq!((*seen.get(), *view.get()), (5, 5));
    assert_eq!(lithia::testing::live_nodes().await, base + 1); // the watcher is freed; `local` is still readable
}
