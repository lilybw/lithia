// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AF: `live_nodes` catches a value cycle (spec §10.1).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_af_live_nodes_catch_a_value_cycle() {
    let base: usize = lithia::testing::live_nodes().await;
    {
        let _tmp: SourceHandle<i32> = node!(0);
    }
    assert_eq!(lithia::testing::live_nodes().await, base); // freed when its last handle dropped
    {
        let holder: SourceHandle<Option<DerivedHandle<bool>>> = node!(None);
        let child: DerivedHandle<bool> = node!(|holder| holder.get().is_some());
        holder.set(Some(child.clone())); // the holder's value holds its own subscriber (spec §10.1)
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 2); // the cycle leaked, and the count shows it
}
