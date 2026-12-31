// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Writes propagating through graphs of derived nodes: chains, fan-outs, diamonds, trees, joins and
//! meshes. They measure what a run costs and what scheduling, delivery and framing add to it.

use super::{Handle, source, write_yielding};
use crate::cases::{self, Case, DEEP, DIAMONDS, TREE};
use crate::measure::{self, Stats};
use lithia::{DerivedHandle, Readable, SourceHandle, node};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A node holding `source + k`.
pub fn follow(source: &SourceHandle<u64>, k: u64) -> DerivedHandle<u64> {
    node!(|source| *source.get() + *k)
}

/// A node holding `source`'s value.
pub fn copy(source: &SourceHandle<u64>) -> DerivedHandle<u64> {
    node!(|source| *source.get())
}

/// `width` nodes reading `source`, each holding its value.
pub fn copies(source: &SourceHandle<u64>, width: usize) -> Vec<Handle> {
    (0..width).map(|_: usize| copy(source)).collect()
}

/// `width` nodes reading `source`, the `k`-th holding `source + k`.
pub fn broad(source: &SourceHandle<u64>, width: u64) -> Vec<Handle> {
    (0..width).map(|k: u64| follow(source, k)).collect()
}

/// `from` and `length` nodes below it, each adding 1, handing every node but the last to `hold`; returns
/// the last: `chain_with(follow(&source, 1), 9, |n: &Handle| held.push(n.clone()))`.
pub fn chain_with(from: Handle, length: u64, mut hold: impl FnMut(&Handle)) -> Handle {
    (0..length).fold(from, |prev: Handle, _: u64| -> Handle {
        hold(&prev);
        node!(|prev| *prev.get() + 1)
    })
}

/// `from` and `length` nodes below it, each adding 1 to the one before; returns the last.
pub fn chain(from: Handle, length: u64) -> Handle {
    chain_with(from, length, |_: &Handle| {})
}

/// A source and a chain of nodes below it, each adding 1 to the one before, every node's handle held:
/// a write runs every node in turn, so it measures a run and the step from one run to the next.
pub struct Chain {
    pub source: SourceHandle<u64>,
    /// The chain, from the source's child to the tail.
    pub nodes: Vec<Handle>,
}

impl Chain {
    /// A chain of `length` nodes, at least one, below a source holding 0.
    pub fn new(length: u64) -> Chain {
        let source: SourceHandle<u64> = super::source(0);
        let mut nodes: Vec<Handle> = Vec::new();
        let tail: Handle = chain_with(follow(&source, 1), length - 1, |n: &Handle| nodes.push(n.clone()));
        nodes.push(tail);
        Chain { source, nodes }
    }

    /// The last node, which holds the source's value plus the chain's length.
    pub fn tail(&self) -> &Handle {
        self.nodes.last().expect("a chain has a node")
    }

    /// What every node of the chain holds, summed; a read of each.
    pub fn read_all(&self) -> u64 {
        self.nodes.iter().fold(0, |sum: u64, link: &Handle| sum.wrapping_add(*link.get()))
    }
}

/// One diamond below `a`, a source or a node, as in `diamond(&source)`: `b = a + 1`, `c = 2a`, and the
/// returned `b + c`.
pub fn diamond<A: Readable<Value = u64> + Clone + Send + Sync + 'static>(a: &A) -> DerivedHandle<u64> {
    let b: DerivedHandle<u64> = node!(|a| a.get().wrapping_add(1));
    let c: DerivedHandle<u64> = node!(|a| a.get().wrapping_mul(2));
    node!(|b, c| b.get().wrapping_add(*c.get()))
}

/// `count` diamonds in a row below `source`, each reading the last one's bottom; returns the last bottom.
pub fn diamonds(source: &SourceHandle<u64>, count: u64) -> Handle {
    let first: Handle = diamond(source);
    (1..count).fold(first, |a: Handle, _: u64| -> Handle { diamond(&a) })
}

/// A binary tree of nodes summing `sources`, whose count is a power of two; returns its root.
pub fn tree(sources: &[SourceHandle<u64>]) -> Handle {
    let mut level: Vec<Handle> = sources
        .chunks(2)
        .map(|pair: &[SourceHandle<u64>]| -> Handle {
            let (x, y): (&SourceHandle<u64>, &SourceHandle<u64>) = (&pair[0], &pair[1]);
            node!(|x, y| *x.get() + *y.get())
        })
        .collect();
    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|pair: &[Handle]| -> Handle {
                let (x, y): (&Handle, &Handle) = (&pair[0], &pair[1]);
                node!(|x, y| *x.get() + *y.get())
            })
            .collect();
    }
    level.remove(0)
}

/// A node reading `source` whose value no write changes (`cases::cut`), so nothing below it reruns.
pub fn cut(source: &SourceHandle<u64>) -> DerivedHandle<u64> {
    node!(|source| cases::cut(*source.get()))
}

/// Pairs of nodes in `layers` layers below a source, each pair the sum and the larger of the pair
/// above, every handle held: a write runs every node once, in order.
pub struct Layers {
    pub source: SourceHandle<u64>,
    /// The last layer's sum.
    pub left: Handle,
    /// The last layer's larger.
    pub right: Handle,
    above: Vec<Handle>,
}

impl Layers {
    /// `layers` layers below a source holding 0, whose first pair holds `source + 1` and `source + 2`.
    pub fn new(layers: usize) -> Layers {
        let source: SourceHandle<u64> = super::source(0);
        let mut left: Handle = follow(&source, 1);
        let mut right: Handle = follow(&source, 2);
        let mut above: Vec<Handle> = Vec::new();
        for _ in 0..layers {
            let (l, r): (Handle, Handle) = (left.clone(), right.clone());
            above.push(l.clone());
            above.push(r.clone());
            left = node!(|l, r| *l.get() + *r.get());
            right = node!(|l, r| (*l.get()).max(*r.get()));
        }
        Layers { source, left, right, above }
    }

    /// The derived nodes, each of which a write runs once.
    pub fn nodes(&self) -> u64 {
        self.above.len() as u64 + 2
    }
}

/// Sources joined into one node through a tree of 8-way joins; the join counts its runs.
pub struct FanIn {
    pub parents: Vec<SourceHandle<u64>>,
    pub join: Handle,
    pub runs: Arc<AtomicU64>,
    _level: Vec<Handle>,
}

impl FanIn {
    /// 64 sources holding 0 under 8 joins of 8, under one join of those.
    pub fn new() -> FanIn {
        let parents: Vec<SourceHandle<u64>> = (0..64).map(|_: usize| source(0)).collect();
        let level: Vec<Handle> = parents
            .chunks(8)
            .map(|group: &[SourceHandle<u64>]| -> Handle {
                let [a, b, c, d, e, f, g, h]: [SourceHandle<u64>; 8] = std::array::from_fn(|i: usize| group[i].clone());
                node!(|a, b, c, d, e, f, g, h| {
                    *a.get() + *b.get() + *c.get() + *d.get() + *e.get() + *f.get() + *g.get() + *h.get()
                })
            })
            .collect();
        let [a, b, c, d, e, f, g, h]: [Handle; 8] = std::array::from_fn(|i: usize| level[i].clone());
        let runs: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
        let counter: Arc<AtomicU64> = runs.clone();
        let join: DerivedHandle<u64> = node!(|a, b, c, d, e, f, g, h| {
            counter.fetch_add(1, Ordering::Relaxed);
            *a.get() + *b.get() + *c.get() + *d.get() + *e.get() + *f.get() + *g.get() + *h.get()
        });
        FanIn { parents, join, runs, _level: level }
    }

    /// Writes `1..=writes` to every parent from a lithia task of its own, yielding after each write,
    /// then waits for the join to settle: contention on the scheduling locks of the joins.
    pub async fn write_from_tasks(&self, writes: u64) {
        let tasks: Vec<lithia::JoinHandle<()>> = self
            .parents
            .iter()
            .map(|parent: &SourceHandle<u64>| -> lithia::JoinHandle<()> {
                let parent: SourceHandle<u64> = parent.clone();
                lithia::spawn(async move { write_yielding(&parent, 1..=writes).await })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        // Waits for the join's last value on its stream: the engine measured is built without lithia's test support.
        let total: u64 = self.parents.len() as u64 * writes;
        let mut values: lithia::Changes<u64> = self.join.changes();
        while let Some(value) = values.next().await {
            if *value == total {
                break;
            }
        }
        assert_eq!(*self.join.get(), total);
    }
}

impl Default for FanIn {
    fn default() -> FanIn {
        FanIn::new()
    }
}

/// Scoped sources bound to each other, each by an effect writing its value to all the others: one outside
/// write reruns the mesh up to n² times. Without a comparator every write propagates.
pub struct Mesh {
    pub nodes: Vec<SourceHandle<u64>>,
    /// Runs of the bindings so far.
    pub runs: Arc<AtomicU64>,
    _bindings: Vec<DerivedHandle<()>>,
}

impl Mesh {
    /// `n` sources holding 0 and their bindings.
    pub fn new(n: usize) -> Mesh {
        let nodes: Vec<SourceHandle<u64>> =
            (0..n).map(|_: usize| -> SourceHandle<u64> { node!(0u64, { no_equals }).scoped() }).collect();
        let runs: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
        let mut bindings: Vec<DerivedHandle<()>> = Vec::new();
        for index in 0..n {
            let me: SourceHandle<u64> = nodes[index].clone();
            let others: Vec<SourceHandle<u64>> = nodes
                .iter()
                .enumerate()
                .filter(|(i, _): &(usize, &SourceHandle<u64>)| *i != index)
                .map(|(_, node): (usize, &SourceHandle<u64>)| node.clone())
                .collect();
            let counter: Arc<AtomicU64> = runs.clone();
            bindings.push(node!(|me| {
                counter.fetch_add(1, Ordering::Relaxed);
                let value: u64 = *me.get();
                for other in others {
                    other.set(value);
                }
            }));
        }
        Mesh { nodes, runs, _bindings: bindings }
    }
}

/// Case `deep`: a write to a source, then a read of the end of a chain of 100 nodes.
pub async fn deep(case: &'static Case) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let tail: Handle = chain(follow(&source, 1), DEEP - 1);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        *tail.get()
    })
    .await
}

/// Case `broad`: a write to a source, then a read of the 1 000 nodes reading it.
pub async fn broad_case(case: &'static Case) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let leaves: Vec<Handle> = broad(&source, cases::BROAD);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        leaves.iter().map(|leaf: &Handle| *leaf.get()).sum()
    })
    .await
}

/// Case `diamonds`: a write to a source, then a read of the end of 10 diamonds in a row.
pub async fn diamonds_case(case: &'static Case) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let tail: Handle = diamonds(&source, DIAMONDS);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        *tail.get()
    })
    .await
}

/// Case `tree`: a write to one of 256 sources, then a read of the root of the tree summing them.
pub async fn tree_case(case: &'static Case) -> Stats {
    let sources: Vec<SourceHandle<u64>> = (0..TREE).map(|_: u64| -> SourceHandle<u64> { node!(0u64) }).collect();
    let root: Handle = tree(&sources);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        sources[cases::tree_slot(i)].set(i);
        lithia::flush().await;
        *root.get()
    })
    .await
}

/// Case `avoidable`: a write to a source whose reader keeps its value, then a read of the end of the
/// 100 nodes below that reader, which need not run.
pub async fn avoidable(case: &'static Case) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let tail: Handle = chain(cut(&source), DEEP);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        *tail.get()
    })
    .await
}
