// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed source nodes and nodes of fields as their maker runs again: what it gives is compared with what it gave last,
//! so that a write from outside stays until it gives another value (spec §4.7, §10.1, Keyed nodes).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, Ref, SourceHandle, State, node};

/// Two sources a maker reads: `x`, which its nodes are made from, and `y`, which only runs it again.
fn read() -> (SourceHandle<u32>, SourceHandle<u32>) {
    (node!(1), node!(1))
}

/// Ten times `value`, counted as it starts to load.
async fn load(loads: Arc<AtomicU32>, value: u32) -> u32 {
    loads.fetch_add(1, Ordering::SeqCst);
    value * 10
}

/// As `load`, once `gate` lets it.
async fn gated(gate: Arc<tokio::sync::Semaphore>, loads: Arc<AtomicU32>, value: u32) -> u32 {
    loads.fetch_add(1, Ordering::SeqCst);
    let _permit: Result<tokio::sync::SemaphorePermit<'_>, tokio::sync::AcquireError> = gate.acquire().await;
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

/// Each emit is compared for itself, as each field of the short form is: a write to one output stays where only what
/// another's load is made from changed.
#[lithia::test]
async fn an_emits_load_is_compared_by_what_its_own_expression_is_made_of() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let short = node!(b: load(loads.clone(), *x.get()), c: load(loads.clone(), *y.get()), { key: 0u8 });
        let explicit = node!(
            (b, c) {
                emit { b: load(loads.clone(), *x.get()) };
                emit { c: load(loads.clone(), *y.get()) };
            },
            { key: 0u8 }
        );
        let returned = node!(
            (b) {
                emit { b: load(loads.clone(), *x.get()) };
                load(loads.clone(), *y.get())
            },
            { key: 0u8 }
        );
        let left = node!(
            (b) {
                emit { b: load(loads.clone(), *x.get()) };
                return load(loads.clone(), *y.get());
            },
            { key: 0u8 }
        );
        vec![
            short.b.clone(),
            explicit.b.clone(),
            returned.b.clone(),
            left.b.clone(),
            short.c.clone(),
            explicit.c.clone(),
            returned.node.handle().clone(),
            left.node.handle().clone(),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10; 8], 8));
    for node in &made {
        node.set(99);
    }
    x.set(2);
    lithia::flush().await;
    let expected: Vec<u32> = [[20; 4], [99; 4]].concat();
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (expected, 12), "only `x` changed");
    assert_eq!(ids(&made_by(&maker)), ids(&made));
}

/// A load is made of what its expression names, a local as what it was made from, a handle by the value it holds. What
/// the block reads or writes beside it starts nothing again.
#[lithia::test]
async fn what_a_block_does_beside_an_emit_starts_no_load_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let attempts: SourceHandle<u32> = node!(0);
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let store = node!(
            (local, held) {
                attempts.update(|attempts: &u32| attempts + 1);
                let id: u32 = (*x.get() + *y.get() / 4) / 2;
                emit { local: load(loads.clone(), id) };
                emit { held: load(loads.clone(), *x.get()) };
            },
            { key: 0u8 }
        );
        vec![store.local.clone(), store.held.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![0, 10], 2));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![0, 10], 3), "`id` is made from `y`");
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10, 20], 5));
    x.set(3);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10, 30], 7), "`id` is made from `x`");
    assert_eq!(*attempts.get(), 4);
}

/// A load that goes through the block's own locals starts again exactly when it does with their expressions written out.
#[allow(clippy::needless_late_init, reason = "a local assigned after its `let` is one of the cases")]
#[lithia::test]
async fn a_local_counts_as_what_it_was_made_from() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    macro_rules! same_as_written_out {
        ($case:literal, |$x:ident, $y:ident, $load:ident| $made:expr) => {{
            let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
            let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = (x.clone(), y.clone());
            x.set(2);
            y.set(1);
            lithia::flush().await;
            let started: Arc<AtomicU32> = loads.clone();
            let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
                let ($x, $y): (u32, u32) = (*x.get(), *y.get());
                let $load = |id: u32| load(started.clone(), id);
                let store = $made;
                vec![store.c.clone()]
            });
            lithia::flush().await;
            let first: Vec<u32> = held_by(&made_by(&maker)).await;
            assert_eq!(loads.load(Ordering::SeqCst), 1, "{}", $case);
            y.set(2);
            lithia::flush().await;
            let beside: (Vec<u32>, u32) = (held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst));
            assert_eq!(beside, (first.clone(), 1), "{}: only `y` changed", $case);
            x.set(4);
            lithia::flush().await;
            let after: Vec<u32> = held_by(&made_by(&maker)).await;
            assert!(after != first && loads.load(Ordering::SeqCst) == 2, "{}: {after:?} after `x` changed", $case);
        }};
    }
    same_as_written_out!("written out", |x, y, load| node!(
        (b, c) { emit { b: y }; emit { c: load(x / 2) }; }, { key: 0u8 }
    ));
    same_as_written_out!("a local", |x, y, load| node!(
        (b, c) { let half = x / 2; emit { b: y }; emit { c: load(half) }; }, { key: 0u8 }
    ));
    same_as_written_out!("one local by another, beside one of `y`", |x, y, load| node!(
        (b, c) {
            let half = x / 2;
            let other = y + 1;
            let more = half + 1;
            emit { b: other, c: load(more) };
        },
        { key: 0u8 }
    ));
    same_as_written_out!("a local of the same name", |x, y, load| node!(
        (b, c) { emit { b: y }; let x = x / 2; emit { c: load(x) }; }, { key: 0u8 }
    ));
    same_as_written_out!("a list filled in a loop", |x, y, load| node!(
        (b, c) {
            emit { b: y };
            let mut all = Vec::new();
            for id in 0..x {
                all.push(id);
            }
            emit { c: load(all.len() as u32) };
        },
        { key: 0u8 }
    ));
    same_as_written_out!("a local assigned later", |x, y, load| node!(
        (b, c) {
            emit { b: y };
            let id;
            if x > 2 {
                id = 7;
            } else {
                id = 3;
            }
            emit { c: load(id) };
        },
        { key: 0u8 }
    ));
    same_as_written_out!("a local borrowed to be changed", |x, y, load| node!(
        (b, c) {
            emit { b: y };
            let mut total = 0u32;
            let into = &mut total;
            *into += x;
            emit { c: load(total) };
        },
        { key: 0u8 }
    ));
    same_as_written_out!("a pattern in the emit's own statement", |x, y, load| node!(
        (b, c) {
            emit { b: y };
            for id in x..x + 1 {
                emit { c: load(id) };
            }
        },
        { key: 0u8 }
    ));
    same_as_written_out!("a closure of the block's own", |x, y, load| node!(
        (b, c) { emit { b: y }; let half = || x / 2; emit { c: load(half()) }; }, { key: 0u8 }
    ));
    same_as_written_out!("a name from outside that the block changes", |x, y, load| {
        let mut total: u32 = 0;
        node!(
            (b, c) {
                emit { b: y };
                total += x;
                let half = total / 2;
                emit { c: load(half) };
            },
            { key: 0u8 }
        )
    });
    same_as_written_out!("a list from outside that the block changes", |x, y, load| {
        let mut all: Vec<u32> = Vec::new();
        node!(
            (b, c) {
                emit { b: y };
                all.push(x);
                let last = all[0];
                emit { c: load(last) };
            },
            { key: 0u8 }
        )
    });
    same_as_written_out!("an entry of a map from outside that an emit changes", |x, y, load| {
        let mut all: BTreeMap<u32, u32> = BTreeMap::new();
        node!(
            (b, c) {
                emit { b: y };
                let entry = all.entry(1).or_insert(0);
                emit { b: next(entry, x), c: load(*entry) };
            },
            { key: 0u8 }
        )
    });
    // From here on no local stands between what the block changes and the load.
    macro_rules! same_through_a_shared_handle {
        ($case:literal, |$x:ident, $y:ident, $load:ident, $total:ident, $cell:ident| $made:expr) => {{
            let (total, cell): (Arc<AtomicU32>, Arc<Mutex<u32>>) = Default::default();
            same_as_written_out!($case, |$x, $y, $load| {
                let ($total, $cell): (Arc<AtomicU32>, Arc<Mutex<u32>>) = (total.clone(), cell.clone());
                $made
            });
        }};
    }
    same_through_a_shared_handle!("a counter that a statement stores", |x, y, load, total, _cell| node!(
        (b, c) { emit { b: y }; total.store(x, Ordering::SeqCst); emit { c: load(total.load(Ordering::SeqCst)) }; },
        { key: 0u8 }
    ));
    same_through_a_shared_handle!("one stored through a clone", |x, y, load, total, _cell| node!(
        (b, c) {
            emit { b: y };
            let shared = total.clone();
            shared.store(x, Ordering::SeqCst);
            emit { c: load(total.load(Ordering::SeqCst)) };
        },
        { key: 0u8 }
    ));
    same_through_a_shared_handle!("one stored in the emit's own statement", |x, y, load, total, _cell| node!(
        (b, c) {
            emit { b: y };
            {
                total.store(x, Ordering::SeqCst);
                emit { c: load(total.load(Ordering::SeqCst)) };
            }
        },
        { key: 0u8 }
    ));
    same_through_a_shared_handle!("one lent to a function", |x, y, load, total, _cell| node!(
        (b, c) { emit { b: y }; store(&total, x); emit { c: load(total.load(Ordering::SeqCst)) }; }, { key: 0u8 }
    ));
    same_through_a_shared_handle!("a mutex's value", |x, y, load, _total, cell| node!(
        (b, c) { emit { b: y }; *cell.lock().unwrap() = x; emit { c: load(*cell.lock().unwrap()) }; }, { key: 0u8 }
    ));
    same_through_a_shared_handle!("a guard in a block of its own", |x, y, load, _total, cell| node!(
        (b, c) {
            emit { b: y };
            {
                let mut held = cell.lock().unwrap();
                *held = x;
            }
            emit { c: load(*cell.lock().unwrap()) };
        },
        { key: 0u8 }
    ));
    same_through_a_shared_handle!("a guard let go of", |x, y, load, _total, cell| node!(
        (b, c) {
            emit { b: y };
            let mut held = cell.lock().unwrap();
            *held = x;
            drop(held);
            emit { c: load(*cell.lock().unwrap()) };
        },
        { key: 0u8 }
    ));
    same_through_a_shared_handle!("a guard that a pattern binds", |x, y, load, _total, cell| node!(
        (b, c) {
            emit { b: y };
            if let Ok(mut held) = cell.lock() {
                *held = x;
            }
            emit { c: load(*cell.lock().unwrap()) };
        },
        { key: 0u8 }
    ));
}

/// Stores `value` in `total`.
fn store(total: &AtomicU32, value: u32) {
    total.store(value, Ordering::SeqCst);
}

/// A copy that the block changes is another value, so a load of what it was copied from is not made of what changes it.
#[lithia::test]
async fn a_copy_that_a_block_changes_starts_no_load_of_the_original_again() {
    let page: SourceHandle<u32> = node!(1);
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let started: Arc<AtomicU32> = loads.clone();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|page| {
        let (base, page): (Vec<u32>, u32) = (vec![7], *page.get());
        let store = node!(
            (pages, first) {
                let mut all = base.clone();
                all.push(page);
                emit { pages: all.len() as u32 + page, first: load(started.clone(), base[0]) };
            },
            { key: 0u8 }
        );
        vec![store.pages.clone(), store.first.clone()]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, vec![3, 70]);
    page.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![4, 70], 1));
}

/// A macro that the block defines may name anything, so a load beside it starts with each run of the block.
#[lithia::test]
async fn a_load_beside_a_macro_that_the_block_defines_always_starts_again() {
    let x: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let now: u32 = *x.get();
        let through_a_local = node!(
            (c) {
                let then = now;
                macro_rules! shown { () => { then } }
                emit { c: load(Arc::default(), shown!()) };
            },
            { key: 0u8 }
        );
        let directly = node!(
            (c) {
                macro_rules! shown { () => { now } }
                emit { c: load(Arc::default(), shown!()) };
            },
            { key: 1u8 }
        );
        vec![through_a_local.c.clone(), directly.c.clone()]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, vec![10, 10]);
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, vec![20, 20]);
}

/// Where its requests go to, made outside the block that asks it.
#[derive(Clone, Copy, PartialEq)]
struct Client {
    base: u32,
}

impl Client {
    fn posts(&self, id: u32, page: u32) -> u32 {
        self.base + id * 10 + page
    }

    fn user(&self, id: u32) -> u32 {
        self.base + id
    }
}

/// Adds `by` to `total` and returns it.
fn next(total: &mut u32, by: u32) -> u32 {
    *total += by;
    *total
}

/// An emit only reads the locals it names, so a load beside it or after it is not made of what else it is given, in either
/// order; one that changes a `mut` local, or a name from outside, counts for the loads after it.
#[allow(clippy::needless_late_init, reason = "a local assigned after its `let` is one of the cases")]
#[lithia::test]
async fn an_emit_counts_for_another_load_only_where_it_changes_what_that_is_made_of() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    macro_rules! started_by_page {
        ($case:literal, $user_too:literal, |$id:ident, $page:ident, $posts:ident, $user:ident| $made:expr) => {{
            let started: [Arc<AtomicU32>; 2] = [Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0))];
            let counted = |started: &[Arc<AtomicU32>; 2]| -> [u32; 2] {
                [started[0].load(Ordering::SeqCst), started[1].load(Ordering::SeqCst)]
            };
            let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = (x.clone(), y.clone());
            x.set(2);
            y.set(1);
            lithia::flush().await;
            let of_maker: [Arc<AtomicU32>; 2] = started.clone();
            let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
                let ($id, $page): (u32, u32) = (*x.get(), *y.get());
                let $posts = |of: u32| load(of_maker[0].clone(), of);
                let $user = |of: u32| load(of_maker[1].clone(), of);
                let store = $made;
                vec![store.posts.clone(), store.user.clone()]
            });
            lithia::flush().await;
            let _first: Vec<u32> = held_by(&made_by(&maker)).await;
            assert_eq!(counted(&started), [1, 1], "{}", $case);
            y.set(2);
            lithia::flush().await;
            let _paged: Vec<u32> = held_by(&made_by(&maker)).await;
            assert_eq!(counted(&started), [2, 1 + u32::from($user_too)], "{}: `page` changed", $case);
            x.set(4);
            lithia::flush().await;
            let _other: Vec<u32> = held_by(&made_by(&maker)).await;
            assert_eq!(counted(&started), [3, 2 + u32::from($user_too)], "{}: `id` changed", $case);
        }};
    }
    started_by_page!("the page's first", false, |id, page, posts, user| node!(
        (posts, user) { let id = id + 1; emit { posts: posts(id * 10 + page), user: user(id) }; }, { key: 0u8 }
    ));
    started_by_page!("the page's last", false, |id, page, posts, user| node!(
        (posts, user) { let id = id + 1; emit { user: user(id), posts: posts(id * 10 + page) }; }, { key: 0u8 }
    ));
    started_by_page!("two emits", false, |id, page, posts, user| node!(
        (posts, user) {
            let id = id + 1;
            emit { posts: posts(id * 10 + page) };
            emit { user: user(id) };
        },
        { key: 0u8 }
    ));
    started_by_page!("a clone of it", false, |id, page, posts, user| node!(
        (posts, user) {
            let name = id.to_string();
            emit { posts: posts(name.clone().len() as u32 * 10 + page), user: user(name.parse().unwrap_or(id)) };
        },
        { key: 0u8 }
    ));
    started_by_page!("a client from outside", false, |id, page, posts, user| {
        let client: Client = Client { base: 100 };
        node!(
            (posts, user) {
                let id = id + 1;
                emit { posts: posts(client.posts(id, page)), user: user(client.user(id)) };
            },
            { key: 0u8 }
        )
    });
    started_by_page!("a client of the block's own", false, |id, page, posts, user| node!(
        (posts, user) {
            let client = Client { base: id };
            emit { posts: posts(client.posts(1, page)), user: user(client.user(1)) };
        },
        { key: 0u8 }
    ));
    started_by_page!("a `mut` local lent to the first", true, |id, page, posts, user| node!(
        (posts, user) {
            let mut total = id;
            emit { posts: posts(next(&mut total, page)), user: user(total) };
        },
        { key: 0u8 }
    ));
    started_by_page!("one lent through another local", true, |id, page, posts, user| node!(
        (posts, user) {
            let mut total = id;
            let into = &mut total;
            emit { posts: posts(next(into, page)) };
            emit { user: user(total) };
        },
        { key: 0u8 }
    ));
    started_by_page!("a name from outside that the first changes", true, |id, page, posts, user| {
        let mut total: u32 = id;
        node!(
            (posts, user) {
                let into = &mut total;
                emit { posts: posts(next(into, page)), user: user(*into) };
            },
            { key: 0u8 }
        )
    });
    started_by_page!("a local that the first assigns", true, |id, page, posts, user| node!(
        (posts, user) {
            let of;
            emit { posts: posts({ of = id + page; of }), user: user(of) };
        },
        { key: 0u8 }
    ));
    started_by_page!("a cell that a statement sets", true, |id, page, posts, user| node!(
        (posts, user) {
            let cell = std::cell::Cell::new(id);
            cell.set(id + page);
            emit { posts: posts(id + page), user: user(cell.get()) };
        },
        { key: 0u8 }
    ));
}

/// What the block returns is compared as its emits are, a local of its own as what it was made from.
#[lithia::test]
async fn a_returned_load_through_a_local_is_compared_by_what_the_local_was_made_from() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let (x, y): (u32, u32) = (*x.get(), *y.get());
        let last = node!((b) { let id = x * 2; emit { b: y }; load(loads.clone(), id) }, { key: 0u8 });
        let left = node!((b) { let id = x * 2; emit { b: y }; return load(loads.clone(), id); }, { key: 0u8 });
        vec![last.node.handle().clone(), left.node.handle().clone()]
    });
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![20; 2], 2));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![20; 2], 2));
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![40; 2], 4));
}

/// A `key` asks nothing of the locals a load goes through: one may borrow, have its type inferred later, be assigned
/// later, be no `Clone`, or be moved into the load (spec §4.7).
#[lithia::test]
async fn a_key_asks_nothing_of_the_blocks_own_locals() {
    struct NoClone(u32);
    async fn length(text: String) -> u32 {
        text.len() as u32
    }
    async fn itself(value: u32) -> u32 {
        value
    }

    let source: SourceHandle<u32> = node!(1);
    let rows: Vec<(u32, String)> = vec![(1, "a".to_owned()), (2, "bc".to_owned())];
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|source| {
        let _ = source.get();
        let borrowed =
            node!((c: u32) { let name: &str = &rows[1].1; emit { c: length(name.to_string()) }; }, { key: 0u8 });
        let inferred = node!((c: u32) { let id = "7".parse().unwrap(); emit { c: itself(id) }; }, { key: 0u8 });
        let assigned = node!((c: u32) { let id; emit { c: { id = 5; itself(id) } }; }, { key: 0u8 });
        let changed = node!(
            (c: u32) {
                let mut count: u32 = 0;
                let into: &mut u32 = &mut count;
                emit { c: { *into += 1; itself(*into) } };
            },
            { key: 0u8 }
        );
        let formatted = node!(
            (c: u32) {
                let name: String = rows[1].1.clone();
                emit { c: length(format!("{name:>2}")) };
                drop(name);
            },
            { key: 0u8 }
        );
        let own_type = node!((c: u32) { let held = NoClone(4); emit { c: itself(held.0) }; }, { key: 0u8 });
        let moved = node!((c: u32) { let all: Vec<u32> = vec![4]; emit { c: { let owned = all; itself(owned[0]) } }; }, { key: 0u8 });
        let looped = node!(
            (c: u32) {
                let mut left: Vec<u32> = vec![3, 2, 1];
                while let Some(id) = left.pop() {
                    emit { c: itself(id) };
                }
            },
            { key: 0u8 }
        );
        let each = node!((c: u32) { for row in rows.iter() { emit { c: itself(row.0) }; } }, { key: 0u8 });
        vec![
            borrowed.c.clone(),
            inferred.c.clone(),
            assigned.c.clone(),
            changed.c.clone(),
            formatted.c.clone(),
            own_type.c.clone(),
            moved.c.clone(),
            looped.c.clone(),
            each.c.clone(),
        ]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [2, 7, 5, 1, 2, 4, 4, 3, 2]);
    source.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [2, 7, 5, 1, 2, 4, 4, 3, 2]);
}

/// In a loop the last emit is what the output was given, and an output whose branch isn't taken is given nothing: its
/// load goes on.
#[lithia::test]
async fn emits_in_a_loop_and_in_a_branch_are_compared_by_the_last_of_their_output() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let store = node!(
            (last, first_only) {
                for id in 0..=*x.get() {
                    emit { last: load(loads.clone(), id) };
                }
                if *y.get() == 1 {
                    emit { first_only: load(loads.clone(), 7) };
                }
            },
            { key: 0u8 }
        );
        vec![store.last.clone(), store.first_only.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10, 70]);
    let first: u32 = loads.load(Ordering::SeqCst);
    for node in &made {
        node.set(99);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![99, 99], first));
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [20, 99]);
}

/// Two expressions give two loads, though both are made of the same.
#[lithia::test]
async fn a_load_of_another_expression_starts_though_it_is_made_of_the_same() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let (first, _): (bool, u32) = (*x.get() == 1, *y.get());
        let emitted = node!(
            (out) {
                if first {
                    emit { out: load(loads.clone(), 7) };
                } else {
                    emit { out: load(loads.clone(), 8) };
                }
            },
            { key: 0u8 }
        );
        let returned = node!(
            (_beside: u32 { init: 0 }) {
                if first {
                    return load(loads.clone(), 5);
                }
                load(loads.clone(), 6)
            },
            { key: 1u8 }
        );
        vec![emitted.out.clone(), returned.node.handle().clone()]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [70, 50]);
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![80, 60], 4));
    y.set(3);
    lithia::flush().await;
    assert_eq!(loads.load(Ordering::SeqCst), 4);
}

/// The node's own load goes on while an output's starts again, and lands.
#[lithia::test]
async fn a_load_under_way_goes_on_beside_one_that_starts_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let store = node!(
            (b, c) {
                emit { b: load(Arc::default(), *x.get()) };
                emit { c: gated(gate.clone(), loads.clone(), *y.get()) };
                gated(gate.clone(), loads.clone(), *y.get())
            },
            { key: 0u8 }
        );
        vec![store.b.clone(), store.c.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    lithia_test::until(|| *made[0].get() == 10).await;
    x.set(2);
    lithia_test::until(|| *made[0].get() == 20).await;
    assert_eq!((*made[0].get(), *made[1].get(), *made[2].get()), (20, 0, 0));
    gate.add_permits(4);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20, 10, 10], 2));
}

/// A load that the code of another gave the node itself goes on while an output's starts again: the block gives the same
/// value as before, which leaves the node as it is.
#[lithia::test]
async fn a_load_that_another_loads_code_gave_the_node_goes_on() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let id: u32 = *y.get();
        let (gate, loads): (Arc<tokio::sync::Semaphore>, Arc<AtomicU32>) = (gate.clone(), loads.clone());
        let store = node!(
            (b, c) {
                emit { b: load(Arc::default(), *x.get()) };
                emit {
                    c: async move {
                        emit { node: gated(gate, loads, id) };
                        id
                    }
                };
                5
            },
            { key: 0u8 }
        );
        vec![store.b.clone(), store.c.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    lithia_test::until(|| loads.load(Ordering::SeqCst) == 1 && *made[1].get() == 1).await;
    x.set(2);
    lithia_test::until(|| *made[0].get() == 20).await;
    assert_eq!(*made[2].get(), 5);
    gate.add_permits(4);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20, 1, 10], 1));
}

/// What the code of a load emits to another output lands though the load beside it has started again meanwhile.
#[lithia::test]
async fn the_code_of_a_load_that_goes_on_still_emits_elsewhere() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let id: u32 = *y.get();
        let gate: Arc<tokio::sync::Semaphore> = gate.clone();
        let store = node!(
            (b, c, d: u32, e: u32) {
                emit { b: load(Arc::default(), *x.get()) };
                emit {
                    c: async move {
                        let loaded: u32 = gated(gate, Arc::default(), id).await;
                        emit { d: loaded + 1 };
                        emit { e: async move { loaded + 2 } };
                        loaded
                    }
                };
            },
            { key: 0u8 }
        );
        vec![store.b.clone(), store.c.clone(), store.d.clone(), store.e.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    x.set(2);
    lithia_test::until(|| *made[0].get() == 20).await;
    gate.add_permits(4);
    assert_eq!(held_by(&made).await, [20, 10, 11, 12]);
}

/// A load ended by a block that gave the node nothing isn't one that goes on: given again, it starts again.
#[lithia::test]
async fn a_load_that_has_ended_starts_again_as_it_is_given_again() {
    let x: SourceHandle<u32> = node!(1);
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let loaded = node!(
            {
                if *x.get() != 2 {
                    emit { node: gated(gate.clone(), Arc::default(), 7) };
                }
            },
            { key: 0u8, init: 1 }
        );
        vec![loaded]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    let shows = || (*made[0].node.state().get(), *made[0].get());
    for (value, state) in [(2, lithia::State::Ready), (3, lithia::State::Pending)] {
        x.set(value);
        lithia_test::until(|| shows() == (state, 1)).await;
    }
    gate.add_permits(1);
    lithia_test::until(|| shows() == (lithia::State::Ready, 70)).await;
}

/// A load that a caller handed to the node goes on as its maker, whose block gives the node nothing, runs again.
#[lithia::test]
async fn a_load_from_outside_goes_on_as_the_block_gives_its_node_nothing() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let store = node!(
            (b) {
                emit { b: load(Arc::default(), *x.get()) };
                if *x.get() == 0 {
                    emit { node: 5 };
                }
            },
            { key: 0u8, init: 1 }
        );
        vec![store.b.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    made[1].load(gated(gate.clone(), Arc::default(), *y.get()));
    x.set(2);
    lithia_test::until(|| *made[0].get() == 20).await;
    gate.add_permits(1);
    assert_eq!(held_by(&made).await, [20, 10]);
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

/// Whether comparing two `Fragile` panics.
static FRAGILE_PANICS: AtomicBool = AtomicBool::new(false);

/// A number that cannot always be compared.
#[derive(Clone, Default)]
struct Fragile(u32);

impl PartialEq for Fragile {
    fn eq(&self, other: &Fragile) -> bool {
        assert!(!FRAGILE_PANICS.load(Ordering::SeqCst), "compared");
        self.0 == other.0
    }
}

/// A comparator that panics as its maker gives a value again leaves what was given last to compare the next with.
#[lithia::test]
async fn a_comparator_that_panics_loses_nothing_the_maker_gave() {
    let y: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Option<SourceHandle<Fragile>>> = node!(
        |y| {
            let _ = y.get();
            Some(node!(Fragile(1), { key: 1u32 }))
        },
        { no_equals },
    );
    lithia::flush().await;
    let made: SourceHandle<Fragile> = (*maker.get()).clone().expect("made");
    made.set(Fragile(50));
    lithia::flush().await;
    FRAGILE_PANICS.store(true, Ordering::SeqCst);
    y.set(2);
    lithia::flush().await;
    assert!(maker.node.state().get() == State::Failed, "its run compared the two");
    FRAGILE_PANICS.store(false, Ordering::SeqCst);
    y.set(3);
    lithia::flush().await;
    let again: SourceHandle<Fragile> = (*maker.get()).clone().expect("made");
    assert_eq!((again.get().0, again.id() == made.id()), (50, true));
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
