// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BE: a keyed source node takes the list's value when the list gives another, keeps what was written from elsewhere
//! until then, and keeps its watchers (spec §10.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

use crate::common::{Row, row};

#[lithia::test]
async fn case_be_keyed_source_nodes_take_new_values() {
    let rows: SourceHandle<Vec<Row>> = node!(vec![row(1, "a"), row(2, "b")]);
    let items: DerivedHandle<Vec<SourceHandle<String>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| node!(row.title.clone(), { key: |row| row.id }))
            .collect::<Vec<SourceHandle<String>>>()
    });
    lithia::flush().await;
    let first: SourceHandle<String> = items.get()[0].clone();
    let seen: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _watch: DerivedHandle<()> = node!(|first| {
        let _ = first.get();
        seen.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    assert_eq!(seen.load(Ordering::SeqCst), 1);

    // Reordered with equal values: the same node, not written.
    rows.set(vec![row(2, "b"), row(1, "a")]);
    lithia::flush().await;
    assert_eq!(*items.get()[1].get(), "a");
    assert_eq!(seen.load(Ordering::SeqCst), 1);

    // A new title is written to the node the watcher already follows.
    rows.set(vec![row(2, "b"), row(1, "A")]);
    lithia::flush().await;
    assert_eq!(*first.get(), "A");
    assert_eq!(seen.load(Ordering::SeqCst), 2);

    // A write from elsewhere stays while the list gives the same value, and goes as it gives another.
    first.set("x".to_string());
    lithia::flush().await;
    rows.set(vec![row(1, "A")]);
    lithia::flush().await;
    assert_eq!(*first.get(), "x");
    assert_eq!(seen.load(Ordering::SeqCst), 3);
    rows.set(vec![row(1, "B")]);
    lithia::flush().await;
    assert_eq!(*first.get(), "B");
    assert_eq!(seen.load(Ordering::SeqCst), 4);
}
