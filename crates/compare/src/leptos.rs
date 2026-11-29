// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Leptos's `reactive_graph`, with its thread-safe, reference-counted `ArcRwSignal` and `ArcMemo`.
//! Memos recompute when read, so reading every leaf does the work a write causes.

use crate::cases::{self, CREATE, Case, DEEP, DIAMONDS, PARALLEL, TREE, WORK};
use crate::measure::{self, Stats};
use reactive_graph::computed::ArcMemo;
use reactive_graph::prelude::*;
use reactive_graph::signal::ArcRwSignal;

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
        "parallel" => parallel(PARALLEL, WORK),
        other => unreachable!("no case {other}"),
    }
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
