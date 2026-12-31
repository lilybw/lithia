// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes with a key: what is kept, what is made anew.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, Ref, SourceHandle, node};
use tracing::Level;

use crate::common::{Row, row, texts};

fn values(list: &DerivedHandle<Vec<DerivedHandle<String>>>) -> Vec<Ref<String>> {
    list.get().iter().map(|node: &DerivedHandle<String>| node.get()).collect()
}

/// Case BD: rows keep their nodes by key; only a changed or new row runs, a removed one is freed (spec §10.1).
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

/// Case BE: a keyed source node takes the list's value when the list gives another, keeps what was written from elsewhere
/// until then, and keeps its watchers (spec §10.1).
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

/// Case BF: a keyed node is reclaimed only with the same parents; otherwise a new one is created (spec §10.1).
#[lithia::test]
async fn case_bf_new_parents_make_a_new_node() {
    let a: SourceHandle<u32> = node!(1);
    let b: SourceHandle<u32> = node!(10);
    let use_a: SourceHandle<bool> = node!(true);
    let base: usize = lithia::testing::live_nodes().await;
    let made: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_a| {
        let dep: SourceHandle<u32> = if *use_a.get() { a.clone() } else { b.clone() };
        Some(node!(|dep| *dep.get(), { key: 0u8 }))
    });
    let current = || -> DerivedHandle<u32> { (*made.get()).clone().expect("made") };
    lithia::flush().await;
    let first: DerivedHandle<u32> = current();
    assert_eq!(*first.get(), 1);
    use_a.set(false);
    lithia::flush().await;
    assert_eq!(*current().get(), 10);
    // The old node was not reclaimed: it keeps following `a` only while `first` holds it.
    a.set(2);
    lithia::flush().await;
    assert_eq!((*first.get(), *current().get()), (2, 10));
    drop(first);
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}

/// Case BG: duplicate keys are matched in creation order and warned about (spec §10.1, §12).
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

/// Case BH: keyed async nodes keep running when their captures are equal and restart when not (spec §8, §10.1).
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

/// Case BI: a superseded creator's keyed nodes wait for its follow-up run, which reclaims them (spec §10.1).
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

/// Case BJ: a key outside any body has nothing to reclaim; the node is created as usual (spec §10.1, §12).
#[lithia::test]
async fn case_bj_a_key_outside_a_body() {
    let _ = lithia_test::events();
    let base: usize = lithia::testing::live_nodes().await;
    let made: Vec<SourceHandle<u32>> = (0..2).map(|_| node!(7u32, { key: 1u8 })).collect();
    made[0].set(8);
    assert_eq!((*made[0].get(), *made[1].get()), (8, 7));
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    assert!(lithia_test::reported(Level::DEBUG, &["outside a body", concat!(file!(), ":")]));
}

/// Case BN: a reclaim needs the same policies, and takes the creation's comparator (spec §10.1).
#[lithia::test]
async fn case_bn_reclaim_shape_and_comparator() {
    let config: SourceHandle<(bool, bool)> = node!((false, false)); // (non-resilient, compare by tens)
    let input: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let made: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|config| {
        let (strict, by_tens): (bool, bool) = *config.get();
        Some(node!(
            |input| {
                runs.fetch_add(1, Ordering::SeqCst);
                *input.get()
            },
            {
                key: 0u8,
                resilience: if strict { NONE } else { PARTIAL },
                equals: move |a: &u32, b: &u32| by_tens && a / 10 == b / 10,
            },
        ))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*made.get()).clone().unwrap();
    config.set((false, true)); // the same policies: reclaimed without a run, with the new comparator
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    input.set(5); // equal by tens, so the node keeps 0
    lithia::flush().await;
    assert_eq!((*first.get(), runs.load(Ordering::SeqCst)), (0, 2));
    config.set((true, true)); // another resilience: a new node takes the key, and runs
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 3);
}

/// Case CO: a keyed creation reclaims a node only if it reads the same sub-nodes of each parent, so a dependency
/// moved to another output of one host-node makes a new node, which reruns on the output it reads (spec §10.1).
#[lithia::test]
async fn case_co_keyed_reclaim_by_read_masks() {
    let pair = node!((low, high) { emit { low: 1u32, high: 2u32 } });
    let use_low: SourceHandle<bool> = node!(true);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_low| {
        let source: SourceHandle<u32> = if *use_low.get() { pair.low.clone() } else { pair.high.clone() };
        Some(node!(|source| *source.get(), { key: 0u8 }))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_eq!(*first.get(), 1);
    use_low.set(false);
    lithia::flush().await;
    let second: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_ne!(first.id(), second.id(), "the node read another output, so it was made anew");
    assert_eq!(*second.get(), 2);
    pair.high.set(3);
    lithia::flush().await;
    assert_eq!(*second.get(), 3, "the new node reruns when the output it reads changes");
    drop(first);
}
