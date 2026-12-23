// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BH: keyed async nodes keep running when their captures are equal and restart when not (spec §8, §10.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, Ref, SourceHandle, node};

use crate::common::{Row, row};

#[lithia::test]
async fn case_bh_keyed_async_nodes() {
    let rows: SourceHandle<Vec<Row>> = node!(vec![row(1, "a")]);
    let tick: SourceHandle<u32> = node!(0);
    let starts: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let blocks: DerivedHandle<Vec<SourceHandle<String>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| {
                node!(
                    async {
                        starts.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        row.title.to_uppercase()
                    },
                    { key: row.id },
                )
            })
            .collect::<Vec<SourceHandle<String>>>()
    });
    let derived: DerivedHandle<Vec<DerivedHandle<String>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &Row| {
                node!(
                    async |tick| {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        format!("{}{}", row.title, tick.get())
                    },
                    { key: row.id },
                )
            })
            .collect::<Vec<DerivedHandle<String>>>()
    });
    lithia::flush().await;
    let block: SourceHandle<String> = blocks.get()[0].clone();
    let item: DerivedHandle<String> = derived.get()[0].clone();
    lithia::testing::settled(&block).await;
    lithia::testing::settled(&item).await;
    assert_eq!((block.get().as_str(), item.get().as_str(), starts.load(Ordering::SeqCst)), ("A", "a0", 1));

    // An equal row: the block is not restarted and the derived node does not rerun.
    let value: Ref<String> = item.get();
    rows.set(vec![row(1, "a")]);
    lithia::flush().await;
    lithia::testing::settled(&blocks).await;
    lithia::testing::settled(&derived).await;
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert!(Ref::ptr_eq(&value, &derived.get()[0].get()));

    // A changed row restarts the block and reruns the derived node, both in place.
    rows.set(vec![row(1, "b")]);
    lithia::flush().await;
    lithia::testing::settled(&block).await;
    lithia::testing::settled(&item).await;
    assert_eq!((block.get().as_str(), item.get().as_str(), starts.load(Ordering::SeqCst)), ("B", "b0", 2));
    tick.set(1);
    lithia::flush().await;
    lithia::testing::settled(&item).await;
    assert_eq!(*item.get(), "b1");
}
