// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia's workloads: the graphs the harness's cases and the benchmarks build, and what they do to
//! them, by what they exercise. Each function's doc comment says what its workload measures.

pub mod baselines;
pub mod creation;
pub mod graphs;
pub mod lifetimes;
#[cfg(feature = "outputs")]
pub mod outputs;
pub mod sub_nodes;
pub mod work;
pub mod writes;

use crate::cases::{Case, FIELDS, READERS, Series};
use crate::harness::Library;
use crate::measure::Stats;
use lithia::{DerivedHandle, SourceHandle, node};

/// A handle to the derived node most workloads are made of.
pub type Handle = DerivedHandle<u64>;

/// lithia as the harness runs it.
pub const LIBRARY: Library = Library {
    name: "lithia",
    package: "lithia-core",
    version: env!("LITHIA_BENCH_VERSION_LITHIA_CORE"),
    api: "SourceHandle and DerivedHandle from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6)",
    how: "as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per \
          logical core; flush() after each write, then every leaf is read",
};

/// Runs harness case `case` as `#[lithia::main]` runs a body, with `workers` worker threads if given.
pub fn run(case: &'static Case, workers: Option<usize>) -> Stats {
    as_main(workers, harness_case(case))
}

/// Runs one point of a harness series, `width` nodes and `rounds` of work, as [`run`] runs a case.
pub fn point(series: &Series, width: u64, rounds: u64, workers: Option<usize>) -> Stats {
    match series.name {
        "fields" => as_main(workers, sub_nodes::fields_series(width)),
        _ => as_main(workers, work::parallel(width, rounds)),
    }
}

/// Blocks on `future` as a lithia task, as `#[lithia::main]` under `tokio::main` does.
fn as_main<F: std::future::Future>(workers: Option<usize>, future: F) -> F::Output {
    let runtime: tokio::runtime::Runtime =
        main_runtime(workers).enable_all().build().expect("the benchmark's runtime starts");
    runtime.block_on(async move { lithia::__private::entry(future).await })
}

async fn harness_case(case: &'static Case) -> Stats {
    match case.name {
        "deep" => graphs::deep(case).await,
        "broad" => graphs::broad_case(case).await,
        "diamonds" => graphs::diamonds_case(case).await,
        "tree" => graphs::tree_case(case).await,
        "avoidable" => graphs::avoidable(case).await,
        "create" => creation::create(case).await,
        "store" => sub_nodes::store::<FIELDS>(case.name, case.expected, READERS).await,
        "store-all" => sub_nodes::store_all::<FIELDS>(case).await,
        "store-split" => sub_nodes::store_split::<FIELDS>(case).await,
        "store-projections" => sub_nodes::store_projections::<FIELDS>(case).await,
        "store-create" => sub_nodes::store_create::<FIELDS>(case).await,
        "cell" => sub_nodes::cell::<FIELDS>(case).await,
        #[cfg(feature = "outputs")]
        "store-outputs" => outputs::store_outputs(case).await,
        #[cfg(feature = "outputs")]
        "cell-outputs" => outputs::cell_outputs(case).await,
        "parallel" => work::parallel_case().await,
        "write-loop" => lifetimes::write_loop(case).await,
        "hub-drop" => lifetimes::hub_drop(case).await,
        "rerun-children" => creation::rerun_children(case).await,
        "create-writer" => lifetimes::create_writer(case).await,
        "mesh-create" => lifetimes::mesh_create(case).await,
        other => unreachable!("no case {other}"),
    }
}

/// A multi-threaded runtime builder, with `workers` worker threads when the run is limited.
fn main_runtime(workers: Option<usize>) -> tokio::runtime::Builder {
    let mut builder: tokio::runtime::Builder = tokio::runtime::Builder::new_multi_thread();
    if let Some(n) = workers {
        builder.worker_threads(n);
    }
    builder
}

/// A multi-threaded runtime of `threads` workers with every driver enabled.
pub fn runtime(threads: usize) -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(threads).enable_all().build().unwrap()
}

/// A one-thread runtime, on which counts do not depend on stealing.
pub fn current_thread() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

/// Runs a future as a lithia task, so its polls form batches like `#[lithia::main]`:
/// `runtime(2).block_on(lithia_task(async { lithia::flush().await }))`.
pub async fn lithia_task<F>(future: F) -> F::Output
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let (tx, rx): (tokio::sync::oneshot::Sender<F::Output>, tokio::sync::oneshot::Receiver<F::Output>) =
        tokio::sync::oneshot::channel();
    lithia::spawn(async move {
        let _ = tx.send(future.await);
    });
    rx.await.expect("the benchmark task panicked")
}

/// A source node holding `value`.
pub fn source(value: u64) -> SourceHandle<u64> {
    node!(value)
}

/// What `nodes` hold, summed.
pub fn sum(nodes: &[Handle]) -> u64 {
    nodes.iter().map(|n: &Handle| *n.get()).sum()
}

/// Writes each of `values` to `node`, in one batch when called in a lithia task: `write_each(&s, 1..=100)`.
pub fn write_each(node: &SourceHandle<u64>, values: impl IntoIterator<Item = u64>) {
    for value in values {
        node.set(value);
    }
}

/// Writes each of `values` to `node` and waits for the graph below to settle after each:
/// `write_and_flush(&s, 1..=100).await`.
pub async fn write_and_flush(node: &SourceHandle<u64>, values: impl IntoIterator<Item = u64>) {
    for value in values {
        node.set(value);
        lithia::flush().await;
    }
}

/// Writes each of `values` to `node`, yielding to the runtime after each, then flushes:
/// `write_yielding(&s, 1..=100).await`.
pub async fn write_yielding(node: &SourceHandle<u64>, values: impl IntoIterator<Item = u64>) {
    for value in values {
        node.set(value);
        tokio::task::yield_now().await;
    }
    lithia::flush().await;
}
