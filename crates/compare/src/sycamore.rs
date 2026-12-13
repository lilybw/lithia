// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `sycamore-reactive`, single-threaded: `create_signal` and `create_selector`, memos that recompute
//! eagerly when a write propagates and notify only when their value changes. Sycamore has no store,
//! so its store is a signal of a `Vec` with a selector per field.

use lithia_bench::cases::{self, CREATE, Case, DEEP, DIAMONDS, FIELDS, PARALLEL, READERS, TREE, WORK};
use lithia_bench::measure::{self, Stats};
use sycamore_reactive::{
    NodeHandle, ReadSignal, RootHandle, Signal, create_child_scope, create_memo, create_root, create_selector,
    create_signal,
};

type Memo = ReadSignal<u64>;

fn follow(source: Signal<u64>, k: u64) -> Memo {
    create_selector(move || source.get() + k)
}

fn chain(from: Memo, length: u64) -> Memo {
    (0..length).fold(from, |prev: Memo, _: u64| -> Memo { create_selector(move || prev.get() + 1) })
}

fn diamond<R: Fn() -> u64 + Copy + 'static>(a: R) -> Memo {
    let b: Memo = create_selector(move || a().wrapping_add(1));
    let c: Memo = create_selector(move || a().wrapping_mul(2));
    create_selector(move || b.get().wrapping_add(c.get()))
}

/// Builds the case's graph in a root and returns its step.
fn build(name: &str, width: u64, rounds: u64) -> (RootHandle, Box<dyn FnMut(u64) -> u64>) {
    let mut step: Option<Box<dyn FnMut(u64) -> u64>> = None;
    let root: RootHandle = create_root(|| {
        let source: Signal<u64> = create_signal(0);
        step = Some(match name {
            "deep" => {
                let tail: Memo = chain(follow(source, 1), DEEP - 1);
                Box::new(move |i: u64| -> u64 {
                    source.set(i);
                    tail.get()
                })
            }
            "broad" => {
                let leaves: Vec<Memo> = (0..cases::BROAD).map(|k: u64| follow(source, k)).collect();
                Box::new(move |i: u64| -> u64 {
                    source.set(i);
                    leaves.iter().map(|leaf: &Memo| leaf.get()).sum()
                })
            }
            "diamonds" => {
                let first: Memo = diamond(move || source.get());
                let tail: Memo = (1..DIAMONDS).fold(first, |a: Memo, _: u64| -> Memo { diamond(move || a.get()) });
                Box::new(move |i: u64| -> u64 {
                    source.set(i);
                    tail.get()
                })
            }
            "tree" => {
                let sources: Vec<Signal<u64>> = (0..TREE).map(|_: u64| create_signal(0)).collect();
                let mut level: Vec<Memo> = sources
                    .chunks(2)
                    .map(|pair: &[Signal<u64>]| -> Memo {
                        let (x, y): (Signal<u64>, Signal<u64>) = (pair[0], pair[1]);
                        create_selector(move || x.get() + y.get())
                    })
                    .collect();
                while level.len() > 1 {
                    level = level
                        .chunks(2)
                        .map(|pair: &[Memo]| -> Memo {
                            let (x, y): (Memo, Memo) = (pair[0], pair[1]);
                            create_selector(move || x.get() + y.get())
                        })
                        .collect();
                }
                let root: Memo = level[0];
                Box::new(move |i: u64| -> u64 {
                    sources[cases::tree_slot(i)].set(i);
                    root.get()
                })
            }
            "avoidable" => {
                let cut: Memo = create_selector(move || cases::cut(source.get()));
                let tail: Memo = chain(cut, DEEP);
                Box::new(move |i: u64| -> u64 {
                    source.set(i);
                    tail.get()
                })
            }
            "create" => Box::new(|i: u64| -> u64 {
                let mut seen: u64 = 0;
                let scope: NodeHandle = create_child_scope(|| {
                    let fresh: Signal<u64> = create_signal(i);
                    seen = chain(follow(fresh, 1), CREATE - 1).get();
                });
                scope.dispose();
                seen
            }),
            "store" | "store-projections" | "store-outputs" => projected_store(FIELDS, READERS),
            "fields" => projected_store(width as usize, 1),
            "store-all" => {
                let store: Signal<Vec<u64>> = create_signal(vec![0; FIELDS]);
                let nodes: Vec<Memo> = projected(&projections(store, FIELDS), READERS);
                Box::new(move |i: u64| -> u64 {
                    store.update(|v: &mut Vec<u64>| (0..FIELDS).for_each(|f: usize| v[f] = cases::all_field(i, f)));
                    sum(&nodes)
                })
            }
            "store-split" => {
                let sources: Vec<Signal<u64>> = (0..FIELDS).map(|_: usize| create_signal(0)).collect();
                let nodes: Vec<Memo> =
                    sources.iter().flat_map(|s: &Signal<u64>| (0..READERS).map(move |r: u64| follow(*s, r))).collect();
                Box::new(move |i: u64| -> u64 {
                    sources[cases::field_slot(i, FIELDS)].set(i);
                    sum(&nodes)
                })
            }
            "store-create" => Box::new(|i: u64| -> u64 {
                let mut seen: u64 = 0;
                let scope: NodeHandle = create_child_scope(|| {
                    let store: Signal<Vec<u64>> =
                        create_signal((0..FIELDS).map(|f: usize| cases::all_field(i, f)).collect());
                    seen = sum(&projected(&projections(store, FIELDS), READERS));
                });
                scope.dispose();
                seen
            }),
            "cell" | "cell-outputs" => {
                let cell: ReadSignal<Vec<u64>> = create_memo(move || {
                    let x: u64 = source.get();
                    (0..FIELDS).map(|f: usize| cases::output(x, FIELDS, f)).collect()
                });
                let outputs: Vec<Memo> =
                    (0..FIELDS).map(|f: usize| create_selector(move || cell.with(|v: &Vec<u64>| v[f]))).collect();
                let nodes: Vec<Memo> = projected(&outputs, READERS);
                Box::new(move |i: u64| -> u64 {
                    source.set(i);
                    sum(&nodes)
                })
            }
            "parallel" => {
                let nodes: Vec<Memo> =
                    (0..width).map(|k: u64| create_selector(move || cases::work(source.get() + k, rounds))).collect();
                Box::new(move |i: u64| -> u64 {
                    source.set(i);
                    nodes.iter().fold(0, |sum: u64, node: &Memo| sum.wrapping_add(node.get()))
                })
            }
            other => unreachable!("no case {other}"),
        });
    });
    (root, step.expect("the root ran its builder"))
}

fn sum(nodes: &[Memo]) -> u64 {
    nodes.iter().map(|n: &Memo| n.get()).sum()
}

/// A selector projecting each field of a signal of a `Vec`.
fn projections(store: Signal<Vec<u64>>, n: usize) -> Vec<Memo> {
    (0..n).map(|f: usize| create_selector(move || store.with(|v: &Vec<u64>| v[f]))).collect()
}

/// `readers` selectors for each of `memos`, the `r`-th reading it plus `r`.
fn projected(memos: &[Memo], readers: u64) -> Vec<Memo> {
    memos
        .iter()
        .flat_map(|m: &Memo| {
            (0..readers).map(move |r: u64| -> Memo {
                let m: Memo = *m;
                create_selector(move || m.get() + r)
            })
        })
        .collect()
}

/// A store of `n` fields as a signal and a selector per field, and `readers` per field; a write sets one field.
fn projected_store(n: usize, readers: u64) -> Box<dyn FnMut(u64) -> u64> {
    let store: Signal<Vec<u64>> = create_signal(vec![0; n]);
    let nodes: Vec<Memo> = projected(&projections(store, n), readers);
    Box::new(move |i: u64| -> u64 {
        store.update(|v: &mut Vec<u64>| v[cases::field_slot(i, n)] = i);
        sum(&nodes)
    })
}

pub fn run(case: &Case) -> Stats {
    drive(case.name, case.expected, PARALLEL, WORK)
}

/// A store of `n` fields, one reader each, as in `store`.
pub fn fields_series(n: u64) -> Stats {
    drive("fields", move |i: u64| -> u64 { cases::slots_sum(i, n) }, n, 0)
}

/// `width` nodes that each do `rounds` of work on the source.
pub fn parallel(width: u64, rounds: u64) -> Stats {
    drive("parallel", move |i: u64| -> u64 { cases::parallel_sum(i, width, rounds) }, width, rounds)
}

/// Builds a case's graph in a root and times its writes.
fn drive(name: &str, expected: impl Fn(u64) -> u64, width: u64, rounds: u64) -> Stats {
    let (root, mut step): (RootHandle, Box<dyn FnMut(u64) -> u64>) = build(name, width, rounds);
    let stats: Stats = root.run_in(|| measure::sync(name, expected, |i: u64| step(i)));
    root.dispose();
    stats
}
