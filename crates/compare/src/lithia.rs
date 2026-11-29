// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia: `node!` sources and derived nodes in a tokio task on a multi-threaded runtime. A write
//! propagates on the runtime's worker threads; `flush` waits for it, and the leaves are then read.

use crate::cases::{self, CREATE, Case, DEEP, DIAMONDS, PARALLEL, TREE, WORK};
use crate::measure::{self, Stats};
use lithia::{DerivedNode, Readable, SourceNode, node};

type Node = DerivedNode<u64>;

fn follow(source: &SourceNode<u64>, k: u64) -> Node {
    node!(|source| *source.get() + *k)
}

fn chain(from: Node, length: u64) -> Node {
    (0..length).fold(from, |prev: Node, _: u64| -> Node { node!(|prev| *prev.get() + 1) })
}

fn diamond<A: Readable<Value = u64> + Clone + Send + Sync + 'static>(a: &A) -> Node {
    let b: Node = node!(|a| a.get().wrapping_add(1));
    let c: Node = node!(|a| a.get().wrapping_mul(2));
    node!(|b, c| b.get().wrapping_add(*c.get()))
}

pub async fn run(case: &'static Case) -> Stats {
    let source: SourceNode<u64> = node!(0u64);
    match case.name {
        "deep" => {
            let tail: Node = chain(follow(&source, 1), DEEP - 1);
            measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
                source.set(i);
                lithia::flush().await;
                *tail.get()
            })
            .await
        }
        "broad" => {
            let leaves: Vec<Node> = (0..cases::BROAD).map(|k: u64| follow(&source, k)).collect();
            measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
                source.set(i);
                lithia::flush().await;
                leaves.iter().map(|leaf: &Node| *leaf.get()).sum()
            })
            .await
        }
        "diamonds" => {
            let first: Node = diamond(&source);
            let tail: Node = (1..DIAMONDS).fold(first, |a: Node, _: u64| -> Node { diamond(&a) });
            measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
                source.set(i);
                lithia::flush().await;
                *tail.get()
            })
            .await
        }
        "tree" => {
            let sources: Vec<SourceNode<u64>> = (0..TREE).map(|_: u64| -> SourceNode<u64> { node!(0u64) }).collect();
            let mut level: Vec<Node> = sources
                .chunks(2)
                .map(|pair: &[SourceNode<u64>]| -> Node {
                    let (x, y): (&SourceNode<u64>, &SourceNode<u64>) = (&pair[0], &pair[1]);
                    node!(|x, y| *x.get() + *y.get())
                })
                .collect();
            while level.len() > 1 {
                level = level
                    .chunks(2)
                    .map(|pair: &[Node]| -> Node {
                        let (x, y): (&Node, &Node) = (&pair[0], &pair[1]);
                        node!(|x, y| *x.get() + *y.get())
                    })
                    .collect();
            }
            let root: Node = level.remove(0);
            measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
                sources[cases::tree_slot(i)].set(i);
                lithia::flush().await;
                *root.get()
            })
            .await
        }
        "avoidable" => {
            let cut: Node = node!(|source| cases::cut(*source.get()));
            let tail: Node = chain(cut, DEEP);
            measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
                source.set(i);
                lithia::flush().await;
                *tail.get()
            })
            .await
        }
        "create" => {
            measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
                let fresh: SourceNode<u64> = node!(i);
                let tail: Node = chain(follow(&fresh, 1), CREATE - 1);
                lithia::flush().await;
                *tail.get()
            })
            .await
        }
        "parallel" => parallel(PARALLEL, WORK).await,
        other => unreachable!("no case {other}"),
    }
}

/// `width` nodes that each do `rounds` of work on the source.
pub async fn parallel(width: u64, rounds: u64) -> Stats {
    let source: SourceNode<u64> = node!(0u64);
    let nodes: Vec<Node> =
        (0..width).map(|k: u64| -> Node { node!(|source| cases::work(*source.get() + *k, *rounds)) }).collect();
    measure::asynchronous(
        "parallel",
        move |i: u64| -> u64 { cases::parallel_sum(i, width, rounds) },
        async |i: u64| -> u64 {
            source.set(i);
            lithia::flush().await;
            nodes.iter().fold(0, |sum: u64, node: &Node| sum.wrapping_add(*node.get()))
        },
    )
    .await
}
