// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `sycamore-reactive`, single-threaded: `create_signal` and `create_selector`, memos that recompute
//! eagerly when a write propagates and notify only when their value changes.

use crate::cases::{self, CREATE, Case, DEEP, DIAMONDS, PARALLEL, TREE, WORK};
use crate::measure::{self, Stats};
use sycamore_reactive::{
    NodeHandle, ReadSignal, RootHandle, Signal, create_child_scope, create_root, create_selector, create_signal,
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

pub fn run(case: &Case) -> Stats {
    drive(case.name, case.expected, PARALLEL, WORK)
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
