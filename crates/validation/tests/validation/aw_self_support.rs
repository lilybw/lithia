// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AW: self-support: a node whose value or captured `Arc` holds its parent's handle stays alive (spec §10.1).

use std::sync::Arc;

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::bump;

struct Conn {
    input: SourceHandle<u32>,
}

#[lithia::test]
async fn case_aw_self_support() {
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    {
        let a: SourceHandle<i32> = node!(1);
        let b: SourceHandle<i32> = node!(2);
        let _pick: DerivedHandle<Option<SourceHandle<i32>>> =
            node!(|a, b| Some(if *a.get() > 0 { a.clone() } else { b.clone() }));
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "the selector holds itself through `a`");
    let base: usize = lithia::testing::live_nodes().await;
    {
        let a: SourceHandle<i32> = node!(1);
        let b: SourceHandle<i32> = node!(2);
        let pick: DerivedHandle<Option<SourceHandle<i32>>> =
            node!(|a, b| Some(if *a.get() > 0 { a.clone() } else { b.clone() }));
        lithia::flush().await;
        lithia::dispose(&pick);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "dispose frees it");
    {
        let a: SourceHandle<i32> = node!(1);
        let b: SourceHandle<i32> = node!(2);
        let _pick: DerivedHandle<Option<SourceHandle<i32>>> =
            node!(|a, b| Some(if *a.get() > 0 { a.clone() } else { b.clone() })).scoped();
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "scoped, it goes with its handles");
    {
        let conn: Arc<Conn> = Arc::new(Conn { input: node!(0) });
        let input: SourceHandle<u32> = conn.input.clone();
        node!(|input| {
            let _ = conn.input.get();
            runs.update(bump);
        });
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "the effect holds its parent through the `Arc`");
    let base: usize = lithia::testing::live_nodes().await;
    {
        let conn: Arc<Conn> = Arc::new(Conn { input: node!(0) });
        let input: SourceHandle<u32> = conn.input.clone();
        node!(|input| {
            let _ = conn.input.get();
            runs.update(bump);
        });
        lithia::flush().await;
        lithia::dispose(&input);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "disposing the parent frees it");
}
