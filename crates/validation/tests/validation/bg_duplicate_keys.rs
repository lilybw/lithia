// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BG: duplicate keys are matched in creation order and warned about (spec §10.1, §12).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};
use tracing::Level;

use crate::common::{Row, row, texts};

#[lithia::test]
async fn case_bg_duplicate_keys_match_in_order() {
    let _ = lithia_test::events();
    let rows: SourceHandle<Vec<Row>> = node!(vec![row(1, "a"), row(1, "b")]);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let list: DerivedHandle<Vec<DerivedHandle<String>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| {
                node!(
                    |rows| {
                        let _ = rows.get();
                        runs.fetch_add(1, Ordering::SeqCst);
                        row.title.clone()
                    },
                    { key: row.id },
                )
            })
            .collect::<Vec<DerivedHandle<String>>>()
    });
    lithia::flush().await;
    // Each run of `list` reruns the two rows too, since they depend on `rows`; equal captures add nothing.
    assert_eq!((texts(&list), runs.load(Ordering::SeqCst)), (vec!["a".to_string(), "b".to_string()], 2));
    assert!(lithia_test::reported(Level::WARN, &["same key", concat!(file!(), ":")]));
    rows.set(vec![row(1, "b"), row(1, "a")]);
    lithia::flush().await;
    assert_eq!(texts(&list), ["b", "a"]);
}
