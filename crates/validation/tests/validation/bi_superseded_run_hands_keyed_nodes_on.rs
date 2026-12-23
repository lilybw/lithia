// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BI: a superseded creator's keyed nodes wait for its follow-up run, which reclaims them (spec §10.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, Ref, SourceHandle, node};

use crate::common::{Row, row, texts};

#[lithia::test]
async fn case_bi_a_superseded_run_hands_its_keyed_nodes_on() {
    let rows: SourceHandle<Vec<Row>> = node!(vec![row(1, "a"), row(2, "b")]);
    let seed: SourceHandle<u32> = node!(0);
    let gate: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let list: DerivedHandle<Vec<DerivedHandle<String>>> = node!(async |rows| {
        let current: Ref<Vec<Row>> = rows.get();
        let seed: SourceHandle<u32> = seed.clone();
        let made: Vec<DerivedHandle<String>> = current
            .iter()
            .map(|row: &Row| {
                node!(
                    |seed| {
                        let _ = seed.get();
                        runs.fetch_add(1, Ordering::SeqCst);
                        row.title.clone()
                    },
                    { key: row.id },
                )
            })
            .collect();
        if current.len() == 3 {
            gate.notified().await;
        }
        made
    });
    lithia::flush().await;
    lithia::testing::settled(&list).await;
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    // The run for three rows parks after creating row 3; a fourth row supersedes it.
    rows.set(vec![row(1, "a"), row(2, "b"), row(3, "c")]);
    lithia::flush().await;
    while runs.load(Ordering::SeqCst) < 3 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    rows.set(vec![row(1, "a"), row(2, "b"), row(3, "c"), row(4, "d")]);
    lithia::flush().await;
    lithia::testing::settled(&list).await;
    assert_eq!(texts(&list), ["a", "b", "c", "d"]);
    // Rows 1–3 were reclaimed through the superseded run with equal captures; only row 4 is new.
    assert_eq!(runs.load(Ordering::SeqCst), 4);
}
