// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Leptos's `reactive_graph`, with its thread-safe, reference-counted `ArcRwSignal` and `ArcMemo`.
//! Memos recompute when read, so reading every leaf does the work a write causes. A store is a
//! `reactive_stores::ArcStore` of a `Vec`, its fields reached by index.

use lithia_bench::cases::{self, CREATE, Case, DEEP, DIAMONDS, FIELDS, PARALLEL, READERS, TREE, WORK};
use lithia_bench::measure::{self, Stats};
use reactive_graph::computed::ArcMemo;
use reactive_graph::prelude::*;
use reactive_graph::signal::ArcRwSignal;
use reactive_stores::{ArcStore, AtIndex, StoreFieldIterator};

/// One field of a store, reached by its index.
type Field = AtIndex<ArcStore<Vec<u64>>, Vec<u64>>;

type Memo = ArcMemo<u64>;

fn memo(f: impl Fn() -> u64 + Send + Sync + 'static) -> Memo {
    ArcMemo::new(move |_: Option<&u64>| -> u64 { f() })
}

/// A memo of `source + k`.
fn follow(source: &ArcRwSignal<u64>, k: u64) -> Memo {
    let s: ArcRwSignal<u64> = source.clone();
    memo(move || s.get() + k)
}

fn chain(from: Memo, length: u64) -> Memo {
    (0..length).fold(from, |prev: Memo, _: u64| -> Memo { memo(move || prev.get() + 1) })
}

/// One diamond below `a`: `b = a + 1`, `c = 2a`, and the returned `b + c`.
fn diamond<R: Fn() -> u64 + Clone + Send + Sync + 'static>(a: R) -> Memo {
    let (a1, a2): (R, R) = (a.clone(), a);
    let b: Memo = memo(move || a1().wrapping_add(1));
    let c: Memo = memo(move || a2().wrapping_mul(2));
    memo(move || b.get().wrapping_add(c.get()))
}

pub fn run(case: &Case) -> Stats {
    let source: ArcRwSignal<u64> = ArcRwSignal::new(0);
    match case.name {
        "deep" => {
            let tail: Memo = chain(follow(&source, 1), DEEP - 1);
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                source.set(i);
                tail.get()
            })
        }
        "broad" => {
            let leaves: Vec<Memo> = (0..cases::BROAD).map(|k: u64| follow(&source, k)).collect();
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                source.set(i);
                leaves.iter().map(|leaf: &Memo| leaf.get()).sum()
            })
        }
        "diamonds" => {
            let s: ArcRwSignal<u64> = source.clone();
            let first: Memo = diamond(move || s.get());
            let tail: Memo = (1..DIAMONDS).fold(first, |a: Memo, _: u64| -> Memo { diamond(move || a.get()) });
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                source.set(i);
                tail.get()
            })
        }
        "tree" => {
            let sources: Vec<ArcRwSignal<u64>> = (0..TREE).map(|_: u64| ArcRwSignal::new(0)).collect();
            let mut level: Vec<Memo> = sources
                .chunks(2)
                .map(|pair: &[ArcRwSignal<u64>]| -> Memo {
                    let (x, y): (ArcRwSignal<u64>, ArcRwSignal<u64>) = (pair[0].clone(), pair[1].clone());
                    memo(move || x.get() + y.get())
                })
                .collect();
            while level.len() > 1 {
                level = level
                    .chunks(2)
                    .map(|pair: &[Memo]| -> Memo {
                        let (x, y): (Memo, Memo) = (pair[0].clone(), pair[1].clone());
                        memo(move || x.get() + y.get())
                    })
                    .collect();
            }
            let root: Memo = level.remove(0);
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                sources[cases::tree_slot(i)].set(i);
                root.get()
            })
        }
        "avoidable" => {
            let s: ArcRwSignal<u64> = source.clone();
            let cut: Memo = memo(move || cases::cut(s.get()));
            let tail: Memo = chain(cut, DEEP);
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                source.set(i);
                tail.get()
            })
        }
        "create" => measure::sync(case.name, case.expected, |i: u64| -> u64 {
            let fresh: ArcRwSignal<u64> = ArcRwSignal::new(i);
            chain(follow(&fresh, 1), CREATE - 1).get()
        }),
        "store" | "store-outputs" => store(case.name, case.expected, FIELDS, READERS),
        "store-all" => {
            let store: ArcStore<Vec<u64>> = ArcStore::new(vec![0; FIELDS]);
            let nodes: Vec<Memo> = field_readers(&fields(&store, FIELDS), READERS);
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                store.update(|v: &mut Vec<u64>| (0..FIELDS).for_each(|f: usize| v[f] = cases::all_field(i, f)));
                sum(&nodes)
            })
        }
        "store-split" => {
            let sources: Vec<ArcRwSignal<u64>> = (0..FIELDS).map(|_: usize| ArcRwSignal::new(0)).collect();
            let nodes: Vec<Memo> =
                sources.iter().flat_map(|s: &ArcRwSignal<u64>| (0..READERS).map(move |r: u64| follow(s, r))).collect();
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                sources[cases::field_slot(i, FIELDS)].set(i);
                sum(&nodes)
            })
        }
        "store-projections" => {
            let store: ArcRwSignal<Vec<u64>> = ArcRwSignal::new(vec![0; FIELDS]);
            let nodes: Vec<Memo> = projected(&projections(&store, FIELDS), READERS);
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                store.update(|v: &mut Vec<u64>| v[cases::field_slot(i, FIELDS)] = i);
                sum(&nodes)
            })
        }
        "store-create" => measure::sync(case.name, case.expected, |i: u64| -> u64 {
            let store: ArcStore<Vec<u64>> = ArcStore::new((0..FIELDS).map(|f: usize| cases::all_field(i, f)).collect());
            sum(&field_readers(&fields(&store, FIELDS), READERS))
        }),
        "cell" | "cell-outputs" => {
            let s: ArcRwSignal<u64> = source.clone();
            let cell: ArcMemo<Vec<u64>> = ArcMemo::new(move |_: Option<&Vec<u64>>| -> Vec<u64> {
                let x: u64 = s.get();
                (0..FIELDS).map(|f: usize| cases::output(x, FIELDS, f)).collect()
            });
            let outputs: Vec<Memo> = (0..FIELDS)
                .map(|f: usize| -> Memo {
                    let cell: ArcMemo<Vec<u64>> = cell.clone();
                    memo(move || cell.with(|v: &Vec<u64>| v[f]))
                })
                .collect();
            let nodes: Vec<Memo> = projected(&outputs, READERS);
            measure::sync(case.name, case.expected, |i: u64| -> u64 {
                source.set(i);
                sum(&nodes)
            })
        }
        "parallel" => parallel(PARALLEL, WORK),
        other => unreachable!("no case {other}"),
    }
}

fn sum(nodes: &[Memo]) -> u64 {
    nodes.iter().map(|n: &Memo| n.get()).sum()
}

/// Each field of `store` by its index.
fn fields(store: &ArcStore<Vec<u64>>, n: usize) -> Vec<Field> {
    (0..n).map(|f: usize| -> Field { store.clone().at_unkeyed(f) }).collect()
}

/// `readers` memos for each field, the `r`-th reading its field plus `r`.
fn field_readers(fields: &[Field], readers: u64) -> Vec<Memo> {
    fields
        .iter()
        .flat_map(|field: &Field| {
            (0..readers).map(move |r: u64| -> Memo {
                let field: Field = field.clone();
                memo(move || field.get() + r)
            })
        })
        .collect()
}

/// A memo projecting each field of a plain signal.
fn projections(store: &ArcRwSignal<Vec<u64>>, n: usize) -> Vec<Memo> {
    (0..n)
        .map(|f: usize| -> Memo {
            let store: ArcRwSignal<Vec<u64>> = store.clone();
            memo(move || store.with(|v: &Vec<u64>| v[f]))
        })
        .collect()
}

/// `readers` memos for each of `memos`, the `r`-th reading it plus `r`.
fn projected(memos: &[Memo], readers: u64) -> Vec<Memo> {
    memos
        .iter()
        .flat_map(|m: &Memo| {
            (0..readers).map(move |r: u64| -> Memo {
                let m: Memo = m.clone();
                memo(move || m.get() + r)
            })
        })
        .collect()
}

/// A write of one field of a store of `n` fields, then a read of its `readers` per field.
fn store(name: &str, expected: impl Fn(u64) -> u64, n: usize, readers: u64) -> Stats {
    let store: ArcStore<Vec<u64>> = ArcStore::new(vec![0; n]);
    let each: Vec<Field> = fields(&store, n);
    let nodes: Vec<Memo> = field_readers(&each, readers);
    measure::sync(name, expected, |i: u64| -> u64 {
        each[cases::field_slot(i, n)].set(i);
        sum(&nodes)
    })
}

/// A store of `n` fields, one reader each, as in `store`.
pub fn fields_series(n: u64) -> Stats {
    store("fields", move |i: u64| -> u64 { cases::slots_sum(i, n) }, n as usize, 1)
}

/// `width` nodes that each do `rounds` of work on the source.
pub fn parallel(width: u64, rounds: u64) -> Stats {
    let source: ArcRwSignal<u64> = ArcRwSignal::new(0);
    let nodes: Vec<Memo> = (0..width)
        .map(|k: u64| -> Memo {
            let s: ArcRwSignal<u64> = source.clone();
            memo(move || cases::work(s.get() + k, rounds))
        })
        .collect();
    measure::sync(
        "parallel",
        move |i: u64| -> u64 { cases::parallel_sum(i, width, rounds) },
        |i: u64| -> u64 {
            source.set(i);
            nodes.iter().fold(0, |sum: u64, node: &Memo| sum.wrapping_add(node.get()))
        },
    )
}
