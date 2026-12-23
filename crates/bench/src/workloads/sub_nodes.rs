// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Stores and cells on sub-nodes (spec §7.6), reached through the access module: a write to one field
//! reruns only that field's readers. They measure what sub-nodes save, and what they cost, against plain nodes.

use super::graphs::follow;
use super::{Handle, sum};
use crate::cases::{self, Case, READERS};
use crate::measure::{self, Stats};
use lithia::{DerivedHandle, Readable, SourceHandle, node};

lithia::__lita_access!("a9db1e1b");
use lithia_access::{Options, SubNode, SubNodeSet};

/// The sub-nodes in which two stores differ: one per field.
fn differs<const N: usize>(old: &[u64; N], new: &[u64; N]) -> SubNodeSet {
    (0..N)
        .filter(|f: &usize| old[*f] != new[*f])
        .fold(SubNodeSet::EMPTY, |set: SubNodeSet, f: usize| set.with(field(f)))
}

fn field(f: usize) -> SubNode {
    SubNode::value(u8::try_from(f).expect("at most 62 fields"))
}

fn with_sub_nodes<const N: usize>(options: Options<[u64; N]>) -> Options<[u64; N]> {
    lithia_access::sub_nodes(options, u8::try_from(N).expect("at most 62 fields"), differs::<N>)
}

/// A store of `N` fields: a source node with a sub-node per field.
pub fn new_store<const N: usize>(value: [u64; N]) -> SourceHandle<[u64; N]> {
    node!(value, { __layer: with_sub_nodes::<N> })
}

/// `readers` nodes for each field of `store`, a store or a cell, the `r`-th reading only its field's sub-node,
/// plus `r`: `sub_node_readers(&new_store([0; 4]), 2)` makes 8.
pub fn sub_node_readers<const N: usize, S>(store: &S, readers: u64) -> Vec<Handle>
where
    S: Readable<Value = [u64; N]> + Clone + Send + Sync + 'static,
{
    (0..N)
        .flat_map(|f: usize| (0..readers).map(move |r: u64| (f, r)))
        .map(|(f, r): (usize, u64)| -> Handle {
            let reads: [SubNodeSet; 1] = [field(f).into()];
            node!(|store| store.get()[*f] + *r, { __layer: move |o: Options<u64>| lithia_access::reads(o, &reads) })
        })
        .collect()
}

/// Case `store`, and the points of `fields`: a write of one field of a store of `N` sub-nodes, a different
/// one each time, then a read of its `readers` per field.
pub async fn store<const N: usize>(name: &str, expected: impl Fn(u64) -> u64, readers: u64) -> Stats {
    let store: SourceHandle<[u64; N]> = new_store([0; N]);
    let nodes: Vec<Handle> = sub_node_readers(&store, readers);
    measure::asynchronous(name, expected, async |i: u64| -> u64 {
        store.modify(|v: &mut [u64; N]| v[cases::field_slot(i, N)] = i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// Case `store-all`: a write of all `N` fields at once, then a read of every reader.
pub async fn store_all<const N: usize>(case: &'static Case) -> Stats {
    let store: SourceHandle<[u64; N]> = new_store([0; N]);
    let nodes: Vec<Handle> = sub_node_readers(&store, READERS);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        store.set(std::array::from_fn(|f: usize| cases::all_field(i, f)));
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// Case `store-split`: as `store`, with a source for each field instead of one store.
pub async fn store_split<const N: usize>(case: &'static Case) -> Stats {
    let sources: Vec<SourceHandle<u64>> = (0..N).map(|_: usize| -> SourceHandle<u64> { node!(0u64) }).collect();
    let nodes: Vec<Handle> =
        sources.iter().flat_map(|s: &SourceHandle<u64>| (0..READERS).map(move |r: u64| follow(s, r))).collect();
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        sources[cases::field_slot(i, N)].set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// Case `store-projections`: as `store`, the fields in one plain source and a node projecting each.
pub async fn store_projections<const N: usize>(case: &'static Case) -> Stats {
    let store: SourceHandle<[u64; N]> = node!([0; N]);
    let fields: Vec<Handle> = (0..N).map(|f: usize| -> Handle { node!(|store| store.get()[*f]) }).collect();
    let nodes: Vec<Handle> = fields
        .iter()
        .flat_map(|p: &Handle| (0..READERS).map(move |r: u64| -> Handle { node!(|p| *p.get() + *r) }))
        .collect();
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        store.modify(|v: &mut [u64; N]| v[cases::field_slot(i, N)] = i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// Case `store-create`: a store of `N` fields and its readers created, read and dropped per iteration.
pub async fn store_create<const N: usize>(case: &'static Case) -> Stats {
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        let store: SourceHandle<[u64; N]> = new_store(std::array::from_fn(|f: usize| cases::all_field(i, f)));
        let nodes: Vec<Handle> = sub_node_readers(&store, READERS);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// Case `cell`: a write to a source, then a read of the readers of a node computing `N` outputs from
/// it as sub-nodes, of which one changes per write.
pub async fn cell<const N: usize>(case: &'static Case) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let cell: DerivedHandle<[u64; N]> = node!(
        |source| -> [u64; N] { std::array::from_fn(|f: usize| cases::output(*source.get(), N, f)) },
        { init: [0; N], __layer: with_sub_nodes::<N> },
    );
    let nodes: Vec<Handle> = sub_node_readers(&cell, READERS);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// A point of series `fields`: a store of `n` fields, one reader each, as in `store`.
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
