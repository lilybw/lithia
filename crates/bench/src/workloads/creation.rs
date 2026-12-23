// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Creating nodes and letting go of them: graphs built and dropped whole, creators that rebuild their
//! children on every run, keyed rows reclaimed across runs, and effects recreated per item.

use super::graphs::{chain, follow};
use super::lifetimes::watcher;
use super::{Handle, source};
use crate::cases::{CHILDREN, CREATE, Case};
use crate::measure::{self, Stats};
use lithia::{DerivedHandle, SourceHandle, node};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Case `create`: a source and a chain of 1 000 nodes created, the end read, and all of it dropped.
pub async fn create(case: &'static Case) -> Stats {
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        let fresh: SourceHandle<u64> = node!(i);
        let tail: Handle = chain(follow(&fresh, 1), CREATE - 1);
        lithia::flush().await;
        *tail.get()
    })
    .await
}

/// Makes a node, held by support alone, that creates `children` effects reading `k` on every run of
/// `tick`: each write releases the last run's generation of children, which frees them.
pub fn rebuilder(tick: &SourceHandle<u64>, k: &SourceHandle<u64>, children: usize) {
    node!(|tick| {
        let _ = tick.get();
        for _ in 0..*children {
            watcher(k);
        }
    });
}

/// One row of a keyed list.
#[derive(Clone, PartialEq)]
pub struct Item {
    pub id: u64,
    pub value: u64,
}

/// An edit of a keyed list's rows.
pub type Edit = fn(&mut Vec<Item>);

/// The edits a keyed list is rerun with, by name.
pub const EDITS: [(&str, Edit); 4] = [
    ("unchanged", |_: &mut Vec<Item>| {}),
    ("one changed", |rows: &mut Vec<Item>| rows[50].value += 1),
    ("reversed", |rows: &mut Vec<Item>| rows.reverse()),
    ("all changed", |rows: &mut Vec<Item>| rows.iter_mut().for_each(|item: &mut Item| item.value += 1)),
];

/// A list node mapping rows to a derived node each, with or without `key: row.id`: a rerun rebuilds
/// every row's node, or reclaims each by key and reruns only those whose row changed.
pub struct KeyedList {
    data: Vec<Item>,
    rows: SourceHandle<Vec<Item>>,
    _k: SourceHandle<u64>,
    _list: DerivedHandle<Vec<Handle>>,
}

impl KeyedList {
    /// A list of `rows` rows, the `i`-th with id and value `i`.
    pub fn new(rows: u64, keyed: bool) -> KeyedList {
        let data: Vec<Item> = (0..rows).map(|id: u64| Item { id, value: id }).collect();
        let rows: SourceHandle<Vec<Item>> = node!(data.clone());
        let k: SourceHandle<u64> = source(1);
        let list: DerivedHandle<Vec<Handle>> = if keyed {
            node!(|rows| {
                rows.get()
                    .iter()
                    .map(|item: &Item| node!(|k| item.value * *k.get(), { key: item.id }))
                    .collect::<Vec<Handle>>()
            })
        } else {
            node!(|rows| rows.get().iter().map(|item: &Item| node!(|k| item.value * *k.get())).collect::<Vec<Handle>>())
        };
        KeyedList { data, rows, _k: k, _list: list }
    }

    /// Edits the rows with `edit`, writes them and waits for the list and its rows to settle.
    pub async fn rerun(&mut self, edit: Edit) {
        edit(&mut self.data);
        self.rows.set(self.data.clone());
        lithia::flush().await;
    }
}

/// Rows of text, and a node that creates an effect per row on every write of its version: each write
/// drops a generation of effects and their values.
pub struct Printers {
    pub version: SourceHandle<u64>,
    _printers: DerivedHandle<Vec<DerivedHandle<()>>>,
}

impl Printers {
    /// `rows` rows and their printers, under a version holding 0.
    pub fn new(rows: usize) -> Printers {
        let version: SourceHandle<u64> = source(0);
        let rows: Vec<SourceHandle<String>> =
            (0..rows).map(|i: usize| -> SourceHandle<String> { node!(format!("row {i}")) }).collect();
        let shared: Arc<Vec<SourceHandle<String>>> = Arc::new(rows);
        let printers: DerivedHandle<Vec<DerivedHandle<()>>> = node!(|version| {
            let _ = version.get();
            shared
                .iter()
                .map(|row: &SourceHandle<String>| {
                    let row: SourceHandle<String> = row.clone();
                    node!(|row| {
                        std::hint::black_box(row.get().len());
                    })
                })
                .collect::<Vec<DerivedHandle<()>>>()
        });
        Printers { version, _printers: printers }
    }
}

/// Case `rerun-children`: a write to the parent of a node whose every run creates 10 000 handle-less
/// children reading `k`, which releases the last run's; the new children's first runs are counted.
pub async fn rerun_children(case: &'static Case) -> Stats {
    let tick: SourceHandle<u64> = node!(0u64);
    let k: SourceHandle<u64> = node!(0u64);
    let runs: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    let counter: Arc<AtomicU64> = runs.clone();
    let _creator: DerivedHandle<()> = node!(|tick| {
        let _ = tick.get();
        for _ in 0..CHILDREN {
            let counter: Arc<AtomicU64> = counter.clone();
            node!(|k| {
                let _ = k.get();
                counter.fetch_add(1, Ordering::Relaxed);
            });
        }
    });
    lithia::flush().await;
    runs.store(0, Ordering::Relaxed);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        tick.set(i);
        lithia::flush().await;
        runs.swap(0, Ordering::Relaxed)
    })
    .await
}
