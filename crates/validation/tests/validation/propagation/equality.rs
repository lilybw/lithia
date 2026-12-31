// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What counts as equal, and what an equal value stops.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::{Row, row};

/// Case R: an equal parent stops propagation (spec §7.2).
#[lithia::test]
async fn case_r_equal_parent_stops_propagation() {
    let a: SourceHandle<i32> = node!(1);
    let parity: DerivedHandle<i32> = node!(|a| *a.get() % 2, { equals: lithia::eq });
    let runs: SourceHandle<u32> = node!(0);
    let _e: DerivedHandle<()> = node!(|parity| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    a.set(3); // parity stays 1
    lithia::flush().await;
    assert_eq!(*runs.get(), 1); // `_e` was released as unchanged
}

/// Case BK: an `Arc` capture compares by pointer; a capture without `PartialEq` always counts as changed (spec §4.7).
#[lithia::test]
async fn case_bk_captures_without_partial_eq() {
    struct Service(AtomicU32);
    #[derive(Clone)]
    struct Opaque(u32);
    let service: Arc<Service> = Arc::new(Service(AtomicU32::new(0)));
    let opaque: Opaque = Opaque(0);
    let rows: SourceHandle<Vec<Row>> = node!(vec![row(1, "a")], { no_equals });
    let tick: SourceHandle<u32> = node!(0);
    let by_arc: DerivedHandle<Vec<DerivedHandle<u32>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| {
                node!(
                    |tick| {
                        let _ = tick.get();
                        service.0.fetch_add(1, Ordering::SeqCst) + row.id
                    },
                    { key: row.id },
                )
            })
            .collect::<Vec<DerivedHandle<u32>>>()
    });
    let opaque_runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let by_value: DerivedHandle<Vec<DerivedHandle<u32>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| {
                node!(
                    |tick| {
                        let _ = tick.get();
                        opaque_runs.fetch_add(1, Ordering::SeqCst) + opaque.0 + row.id
                    },
                    { key: row.id },
                )
            })
            .collect::<Vec<DerivedHandle<u32>>>()
    });
    lithia::flush().await;
    rows.set(vec![row(1, "a")]);
    lithia::flush().await;
    let _ = (by_arc.get(), by_value.get());
    // The same `Arc`: no rerun. `Opaque` has no `PartialEq`: a rerun on every reclaim.
    assert_eq!(service.0.load(Ordering::SeqCst), 1);
    assert_eq!(opaque_runs.load(Ordering::SeqCst), 2);
}
