// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BK: an `Arc` capture compares by pointer; a capture without `PartialEq` always counts as changed (spec §4.7).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::{Row, row};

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
