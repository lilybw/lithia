// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed source nodes and nodes of fields as their maker runs again: what it gives is compared with what it gave last,
//! so that a write from outside stays until it gives another value (spec §4.7, §10.1, Keyed nodes).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, Ref, SourceHandle, node};

/// Two sources a maker reads: `x`, which its nodes are made from, and `y`, which only runs it again.
fn read() -> (SourceHandle<u32>, SourceHandle<u32>) {
    (node!(1), node!(1))
}

/// Ten times `value`, counted as it starts to load.
async fn load(loads: Arc<AtomicU32>, value: u32) -> u32 {
    loads.fetch_add(1, Ordering::SeqCst);
    value * 10
}

/// The nodes a maker made last.
fn made_by(maker: &DerivedHandle<Vec<SourceHandle<u32>>>) -> Vec<SourceHandle<u32>> {
    maker.get().to_vec()
}

/// What each holds, once it is settled.
async fn held_by(nodes: &[SourceHandle<u32>]) -> Vec<u32> {
    let mut held: Vec<u32> = Vec::new();
    for node in nodes {
        lithia::testing::settled(node).await;
        held.push(*node.get());
    }
    held
}

fn ids(nodes: &[SourceHandle<u32>]) -> Vec<lithia::NodeId> {
    nodes.iter().map(|node: &SourceHandle<u32>| node.id()).collect()
}

/// A value alone, a field's, and one a block emits.
#[lithia::test]
async fn a_write_from_outside_stays_until_the_maker_gives_another_value() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        vec![
            node!(*x.get(), { key: 0u8 }),
            node!((*x.get()), { key: 0u8 }),
            node!(h: *x.get(), { key: 0u8 }).h.clone(),
            node!((h) { emit { h: *x.get() } }, { key: 0u8 }).h.clone(),
            node!({ emit { node: *x.get() } }, { key: 0u8 }),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [1; 5]);
    for node in &made {
        node.set(9);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [9; 5], "the maker gave the same value again");
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [2; 5], "the maker gave another value");
    assert_eq!(ids(&made_by(&maker)), ids(&made));
}

/// What is written last from outside and what the maker gives next may be equal, and the value the maker gives after that
/// is compared with its own.
#[lithia::test]
async fn a_value_given_that_the_node_already_holds_is_still_the_last_given() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        vec![node!(*x.get(), { key: 0u8 }), node!(h: *x.get(), { key: 0u8 }).h.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    for node in &made {
        node.set(2);
    }
    x.set(2);
    lithia::flush().await;
    for node in &made {
        node.set(7);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [7; 2], "2 was given before and is again");
    x.set(1);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [1; 2]);
}

/// With `no_equals` every value the maker gives is a write, as every `set` is.
#[lithia::test]
async fn with_no_equals_each_run_of_the_maker_writes() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        vec![
            node!(*x.get(), { no_equals, key: 0u8 }),
            node!(h: *x.get() { no_equals }, { key: 0u8 }).h.clone(),
            node!((h { no_equals }) { emit { h: *x.get() } }, { key: 0u8 }).h.clone(),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    for node in &made {
        node.set(9);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [1; 3]);
}

/// A load can't be compared, so what its maker makes it from is: a future alone, a field's, one a block emits, and an
/// async block given what the maker read.
#[lithia::test]
async fn a_load_starts_again_only_as_what_it_is_made_from_changed() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        let id: u32 = *x.get();
        vec![
            node!(load(loads.clone(), *x.get()), { key: 0u8 }),
            node!(h: load(loads.clone(), *x.get()), { key: 0u8 }).h.clone(),
            node!((h) { emit { h: load(loads.clone(), *x.get()) } }, { key: 0u8 }).h.clone(),
            node!(async { load(loads.clone(), *id).await }, { key: 0u8 }),
            node!(h: async { load(loads.clone(), *id).await }, { key: 0u8 }).h.clone(),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10; 5], 5));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10; 5], 5), "only `y` changed");
    for node in &made {
        node.set(9);
    }
    y.set(3);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![9; 5], 5), "the write stays");
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20; 5], 10));
    assert_eq!(ids(&made_by(&maker)), ids(&made));
}

/// What a maker reads without naming it has it run no more than a write of its own would: its nodes take the value as it
/// runs again for another reason.
#[lithia::test]
async fn what_a_maker_reads_without_naming_does_not_run_it() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|y| {
        let _ = y.get();
        runs.fetch_add(1, Ordering::SeqCst);
        vec![node!(*x.get(), { key: 0u8 }), node!(h: load(Arc::default(), *x.get()), { key: 0u8 }).h.clone()]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [1, 10]);
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, runs.load(Ordering::SeqCst)), (vec![1, 10], 1));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, runs.load(Ordering::SeqCst)), (vec![2, 20], 2));
}

/// An async block is a body of its own, whether it is the node's, a field's or what a block emits: what it reads without
/// naming it a dependency is left untracked (spec §4.7).
#[lithia::test]
async fn what_an_async_block_reads_without_naming_starts_no_load_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let id: u32 = *x.get();
        let _ = y.get();
        let (loads, y): (Arc<AtomicU32>, SourceHandle<u32>) = (loads.clone(), y.clone());
        vec![
            node!(async { load(loads.clone(), *id + *y.get()).await }, { key: 0u8 }),
            node!(h: async { load(loads.clone(), *id + *y.get()).await }, { key: 0u8 }).h.clone(),
            node!({ emit { node: async move { load(loads, id + *y.get()).await } } }, { key: 0u8 }),
        ]
    });
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![20; 3], 3));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![20; 3], 3));
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![40; 3], 6));
}

/// A block that shows a value until its load is there doesn't show it again while the load is the same.
#[lithia::test]
async fn a_value_shown_until_a_load_is_there_is_not_given_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        let store = node!(
            (h) {
                emit { h: 0 };
                emit { h: load(loads.clone(), *x.get()) };
            },
            { key: 0u8 }
        );
        vec![store.h.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10]);
    y.set(2);
    lithia::flush().await;
    assert_eq!((*made[0].get(), loads.load(Ordering::SeqCst)), (10, 1));
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20], 2));
}

/// Rows that load by their id load once each, however often their list changes.
#[lithia::test]
async fn the_rows_of_a_keyed_list_load_once_each() {
    let rows: SourceHandle<Vec<u32>> = node!(vec![1, 2]);
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let list: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|rows| {
        let mut made: Vec<SourceHandle<u32>> = Vec::new();
        for &id in rows.get().iter() {
            made.push(node!(load(loads.clone(), id), { key: id }));
        }
        made
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&list)).await, [10, 20]);
    rows.set(vec![3, 2, 1]);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&list)).await, loads.load(Ordering::SeqCst)), (vec![30, 20, 10], 3));
}

static CALLS: AtomicU32 = AtomicU32::new(0);

async fn five() -> u32 {
    CALLS.fetch_add(1, Ordering::SeqCst);
    5
}

/// A function's name captures nothing, so its future is loaded once.
#[lithia::test]
async fn a_function_named_as_a_keyed_nodes_value_loads_once() {
    let y: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|y| {
        let _ = y.get();
        vec![node!(five, { key: 0u8 })]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [5]);
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, CALLS.load(Ordering::SeqCst)), (vec![5], 1));
}

/// A plain block runs in each run of its maker, so what else it does is done again.
#[lithia::test]
async fn a_keyed_block_runs_as_often_as_its_maker() {
    let y: SourceHandle<u32> = node!(1);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _maker: DerivedHandle<()> = node!(|y| {
        let _ = y.get();
        node!((h) { runs.fetch_add(1, Ordering::SeqCst); emit { h: 1u32 } }, { key: 0u8 });
    });
    lithia::flush().await;
    y.set(2);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

/// Every kind of field is found again: a value, a node made from two others, a nested node of fields, and a node given.
#[lithia::test]
async fn a_keyed_node_of_fields_is_found_again_whatever_its_fields_are() {
    let (n, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let given: SourceHandle<u32> = node!(4);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    type Made = (Vec<SourceHandle<u32>>, Option<DerivedHandle<u32>>);
    let maker: DerivedHandle<Made> = node!(|n, y| {
        let _ = y.get();
        let store = node!(
            w: 2u32,
            h: *n.get(),
            area: |w, h| {
                runs.fetch_add(1, Ordering::SeqCst);
                *w.get() * *h.get()
            },
            at: node!(left: 3u32),
            given: given.clone(),
            { key: 0u8 },
        );
        (vec![store.w.clone(), store.h.clone(), store.at.left.clone(), store.given.clone()], Some(store.area.clone()))
    });
    lithia::flush().await;
    let made: Ref<Made> = maker.get();
    let (sources, area): (&Vec<SourceHandle<u32>>, &DerivedHandle<u32>) = (&made.0, made.1.as_ref().expect("made"));
    assert_eq!((held_by(sources).await, *area.get()), (vec![2, 1, 3, 4], 2));
    sources[0].set(9);
    sources[1].set(9);
    sources[2].set(9);
    lithia::flush().await;
    assert_eq!((*area.get(), runs.load(Ordering::SeqCst)), (81, 2));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(sources).await, *area.get()), (vec![9, 9, 9, 4], 81));
    assert_eq!(runs.load(Ordering::SeqCst), 2, "nothing `area` reads changed");
    n.set(5);
    lithia::flush().await;
    assert_eq!((held_by(sources).await, *area.get()), (vec![9, 5, 9, 4], 45), "`h` alone was given another value");
    let again: Ref<Made> = maker.get();
    assert_eq!(ids(&again.0), ids(sources));
    assert_eq!(again.1.as_ref().expect("made").id(), area.id());
}

/// A field with a key of its own, in a node of fields without one, stays as long as its key does.
#[lithia::test]
async fn a_field_with_a_key_stays_though_its_node_is_made_anew() {
    let (id, title): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|id, title| {
        let store = node!(title: *title.get(), draft: 0u32 { key: *id.get() });
        vec![store.title.clone(), store.draft.clone()]
    });
    lithia::flush().await;
    let first: Vec<SourceHandle<u32>> = made_by(&maker);
    first[1].set(7);
    title.set(2);
    lithia::flush().await;
    let second: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&second).await, [2, 7]);
    assert_ne!(first[0].id(), second[0].id(), "the rest is made anew");
    id.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [2, 0]);
}

/// A field's own key says for that field alone, whatever its node's is.
#[lithia::test]
async fn a_field_with_a_key_starts_over_though_its_node_stays() {
    let (user, name): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|user, name| {
        let table = node!(name: *name.get(), page: 1u32 { key: *user.get() }, { key: "table" });
        vec![table.name.clone(), table.page.clone()]
    });
    lithia::flush().await;
    let first: Vec<SourceHandle<u32>> = made_by(&maker);
    first[1].set(7);
    name.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [2, 7]);
    user.set(2);
    lithia::flush().await;
    let last: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&last).await, [2, 1]);
    assert_eq!(last[0].id(), first[0].id());
}

/// The key of a node of fields is evaluated once, whatever number of fields shares it.
#[lithia::test]
async fn the_key_of_a_node_of_fields_is_evaluated_once() {
    let y: SourceHandle<u32> = node!(1);
    let keys: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _maker: DerivedHandle<()> = node!(|y| {
        let _ = y.get();
        node!(a: 1u32, b: |a| *a.get(), c: node!(d: 2u32), { key: { keys.fetch_add(1, Ordering::SeqCst); 0u8 } });
    });
    lithia::flush().await;
    assert_eq!(keys.load(Ordering::SeqCst), 1);
}
