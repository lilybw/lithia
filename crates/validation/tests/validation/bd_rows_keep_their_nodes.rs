// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BD: rows keep their nodes by key; only a changed or new row runs, a removed one is freed (spec §10.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, Ref, SourceHandle, node};

use crate::common::{Row, row, texts};

fn values(list: &DerivedHandle<Vec<DerivedHandle<String>>>) -> Vec<Ref<String>> {
    list.get().iter().map(|node: &DerivedHandle<String>| node.get()).collect()
}

#[lithia::test]
async fn case_bd_rows_keep_their_nodes() {
    let rows: SourceHandle<Vec<Row>> = node!(vec![row(1, "a"), row(2, "b")]);
    let suffix: SourceHandle<&'static str> = node!("!");
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let base: usize = lithia::testing::live_nodes().await;
    let list: DerivedHandle<Vec<DerivedHandle<String>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| {
                node!(
                    |suffix| {
                        runs.fetch_add(1, Ordering::SeqCst);
                        format!("{}{}", row.title, suffix.get())
                    },
                    { key: row.id },
                )
            })
            .collect::<Vec<DerivedHandle<String>>>()
    });
    lithia::flush().await;
    assert_eq!(texts(&list), ["a!", "b!"]);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    let before: Vec<Ref<String>> = values(&list);

    // Reordered: both rows are reclaimed with equal captures, so neither runs.
    rows.set(vec![row(2, "b"), row(1, "a")]);
    lithia::flush().await;
    assert_eq!(texts(&list), ["b!", "a!"]);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    let after: Vec<Ref<String>> = values(&list);
    assert!(Ref::ptr_eq(&before[0], &after[1]) && Ref::ptr_eq(&before[1], &after[0]));

    // A changed row reruns in place, a new row is created.
    rows.set(vec![row(2, "B"), row(1, "a"), row(3, "c")]);
    lithia::flush().await;
    assert_eq!(texts(&list), ["B!", "a!", "c!"]);
    assert_eq!(runs.load(Ordering::SeqCst), 4);
    assert_eq!(lithia::testing::live_nodes().await, base + 4);

    // Removed rows are let go of when the list's run ends; the one left reacts alone.
    rows.set(vec![row(3, "c")]);
    lithia::flush().await;
    assert_eq!(texts(&list), ["c!"]);
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    suffix.set("?");
    lithia::flush().await;
    assert_eq!(texts(&list), ["c?"]);
    assert_eq!(runs.load(Ordering::SeqCst), 5);
}
