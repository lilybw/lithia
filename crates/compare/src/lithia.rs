// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia: `node!` sources and derived nodes in a tokio task on a multi-threaded runtime. A write
//! propagates on the runtime's worker threads; `flush` waits for it, and the leaves are then read.
//! A store's fields and a cell's outputs are value ports (spec §7.6), reached as lithion reaches them.

use crate::cases::{self, CREATE, Case, DEEP, DIAMONDS, FIELDS, PARALLEL, READERS, TREE, WORK};
use crate::measure::{self, Stats};
use lithia::{DerivedNode, Readable, SourceNode, node};

lithia::__lithion_access!("7aab4fe8");
use lithia_access::{Options, Port, PortSet};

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
        "store" => store::<FIELDS>(case.name, case.expected, READERS).await,
        "store-all" => store_all::<FIELDS>(case).await,
        "store-split" => store_split::<FIELDS>(case).await,
        "store-projections" => store_projections::<FIELDS>(case).await,
        "store-create" => store_create::<FIELDS>(case).await,
        "cell" => cell::<FIELDS>(case).await,
        #[cfg(feature = "outputs")]
        "store-outputs" => store_outputs(case).await,
        #[cfg(feature = "outputs")]
        "cell-outputs" => cell_outputs(case).await,
        "parallel" => parallel(PARALLEL, WORK).await,
        other => unreachable!("no case {other}"),
    }
}

/// The ports in which two stores differ: one per field.
fn differs<const N: usize>(old: &[u64; N], new: &[u64; N]) -> PortSet {
    (0..N).filter(|f: &usize| old[*f] != new[*f]).fold(PortSet::EMPTY, |set: PortSet, f: usize| set.with(field(f)))
}

fn field(f: usize) -> Port {
    Port::value(u8::try_from(f).expect("at most 62 fields"))
}

fn ported<const N: usize>(options: Options<[u64; N]>) -> Options<[u64; N]> {
    lithia_access::ports(options, u8::try_from(N).expect("at most 62 fields"), differs::<N>)
}

/// A store of `N` fields: a source node with a value port per field.
fn new_store<const N: usize>(value: [u64; N]) -> SourceNode<[u64; N]> {
    node!(value, __layer = ported::<N>)
}

/// `readers` nodes for each field of `store`, the `r`-th reading only its field's port, plus `r`.
fn port_readers<const N: usize, S>(store: &S, readers: u64) -> Vec<Node>
where
    S: Readable<Value = [u64; N]> + Clone + Send + Sync + 'static,
{
    (0..N)
        .flat_map(|f: usize| (0..readers).map(move |r: u64| (f, r)))
        .map(|(f, r): (usize, u64)| -> Node {
            let reads: [PortSet; 1] = [field(f).into()];
            node!(|store| store.get()[*f] + *r, __layer = move |o: Options<u64>| lithia_access::reads(o, &reads))
        })
        .collect()
}

fn sum(nodes: &[Node]) -> u64 {
    nodes.iter().map(|n: &Node| *n.get()).sum()
}

/// A write of one field of a store of `N` ports, then a read of its `readers` per field.
pub async fn store<const N: usize>(name: &str, expected: impl Fn(u64) -> u64, readers: u64) -> Stats {
    let store: SourceNode<[u64; N]> = new_store([0; N]);
    let nodes: Vec<Node> = port_readers(&store, readers);
    measure::asynchronous(name, expected, async |i: u64| -> u64 {
        store.modify(|v: &mut [u64; N]| v[cases::field_slot(i, N)] = i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

async fn store_all<const N: usize>(case: &'static Case) -> Stats {
    let store: SourceNode<[u64; N]> = new_store([0; N]);
    let nodes: Vec<Node> = port_readers(&store, READERS);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        store.set(std::array::from_fn(|f: usize| cases::all_field(i, f)));
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

async fn store_split<const N: usize>(case: &'static Case) -> Stats {
    let sources: Vec<SourceNode<u64>> = (0..N).map(|_: usize| -> SourceNode<u64> { node!(0u64) }).collect();
    let nodes: Vec<Node> =
        sources.iter().flat_map(|s: &SourceNode<u64>| (0..READERS).map(move |r: u64| follow(s, r))).collect();
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        sources[cases::field_slot(i, N)].set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

async fn store_projections<const N: usize>(case: &'static Case) -> Stats {
    let store: SourceNode<[u64; N]> = node!([0; N]);
    let fields: Vec<Node> = (0..N).map(|f: usize| -> Node { node!(|store| store.get()[*f]) }).collect();
    let nodes: Vec<Node> = fields
        .iter()
        .flat_map(|p: &Node| (0..READERS).map(move |r: u64| -> Node { node!(|p| *p.get() + *r) }))
        .collect();
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        store.modify(|v: &mut [u64; N]| v[cases::field_slot(i, N)] = i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

async fn store_create<const N: usize>(case: &'static Case) -> Stats {
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        let store: SourceNode<[u64; N]> = new_store(std::array::from_fn(|f: usize| cases::all_field(i, f)));
        let nodes: Vec<Node> = port_readers(&store, READERS);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

async fn cell<const N: usize>(case: &'static Case) -> Stats {
    let source: SourceNode<u64> = node!(0u64);
    let cell: DerivedNode<[u64; N]> = node!(
        |source| -> [u64; N] { std::array::from_fn(|f: usize| cases::output(*source.get(), N, f)) },
        init = [0; N],
        __layer = ported::<N>
    );
    let nodes: Vec<Node> = port_readers(&cell, READERS);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// A store of `n` fields, one reader each, as in `store`.
pub async fn fields_series(n: u64) -> Stats {
    match n {
        1 => fields_of::<1>().await,
        2 => fields_of::<2>().await,
        4 => fields_of::<4>().await,
        8 => fields_of::<8>().await,
        16 => fields_of::<16>().await,
        32 => fields_of::<32>().await,
        62 => fields_of::<62>().await,
        other => unreachable!("no store of {other} fields"),
    }
}

async fn fields_of<const N: usize>() -> Stats {
    store::<N>("fields", |i: u64| -> u64 { cases::slots_sum(i, N as u64) }, 1).await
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

/// A source host-node with one source output per field, every output's handle in field order.
#[cfg(feature = "outputs")]
macro_rules! output_store {
    ($($f:ident),*) => {{
        let store = node!(($($f { init: 0u64 }),*) {});
        let handles: Vec<SourceNode<u64>> = vec![$(store.$f.clone()),*];
        handles
    }};
}

/// A derived host-node computing one output per field from `source`, every output's handle in field order.
#[cfg(feature = "outputs")]
macro_rules! output_cell {
    ($source:ident; $(($f:ident $at:literal))*) => {{
        let cell = node!(|$source| ($($f),*) {
            let v: u64 = *$source.get();
            emit { $($f: cases::output(v, FIELDS, $at)),* };
        });
        let handles: Vec<Node> = vec![$(cell.$f.clone()),*];
        handles
    }};
}

/// `READERS` nodes for each output, the `r`-th adding `r`.
#[cfg(feature = "outputs")]
fn output_readers<R: Readable<Value = u64> + Clone + Send + Sync + 'static>(outputs: &[R]) -> Vec<Node> {
    outputs.iter().flat_map(|o: &R| (0..READERS).map(move |r: u64| -> Node { node!(|o| *o.get() + *r) })).collect()
}

#[cfg(feature = "outputs")]
async fn store_outputs(case: &'static Case) -> Stats {
    let outputs: Vec<SourceNode<u64>> = output_store!(f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15, f16, f17, f18, f19, f20, f21, f22, f23, f24, f25, f26, f27, f28, f29, f30, f31);
    let nodes: Vec<Node> = output_readers(&outputs);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        outputs[cases::field_slot(i, FIELDS)].set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

#[cfg(feature = "outputs")]
async fn cell_outputs(case: &'static Case) -> Stats {
    let source: SourceNode<u64> = node!(0u64);
    let outputs: Vec<Node> = output_cell!(source; (f0 0) (f1 1) (f2 2) (f3 3) (f4 4) (f5 5) (f6 6) (f7 7) (f8 8) (f9 9) (f10 10) (f11 11) (f12 12) (f13 13) (f14 14) (f15 15) (f16 16) (f17 17) (f18 18) (f19 19) (f20 20) (f21 21) (f22 22) (f23 23) (f24 24) (f25 25) (f26 26) (f27 27) (f28 28) (f29 29) (f30 30) (f31 31));
    let nodes: Vec<Node> = output_readers(&outputs);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}
