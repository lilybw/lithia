// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Heap allocations per operation, counted by a global allocator; steadier than wall time on a
//! shared host. Run with `cargo bench -p lithia-bench --bench allocs`.

use lithia::SourceHandle;
use lithia_bench::measure::{ALLOCATOR, Allocator, allocations};
use lithia_bench::workloads::graphs::{Chain, copies};
use lithia_bench::workloads::{self, Handle, current_thread, lithia_task, write_and_flush, write_yielding};

#[global_allocator]
static GLOBAL: Allocator = ALLOCATOR;

/// The allocations, from [`allocations::start`] to now.
fn counted() -> u64 {
    allocations::stop().0
}

fn per(allocations: u64, operations: u64) -> String {
    format!("{:.1}", allocations as f64 / operations.max(1) as f64)
}

/// Runs a future as a lithia task on a one-thread runtime, so counts do not depend on stealing.
fn run<F>(future: F) -> F::Output
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    current_thread().block_on(lithia_task(future))
}

/// Allocations per run along a chain of synchronous nodes.
fn chain() -> String {
    const LENGTH: u64 = 1_000;
    const ROUNDS: u64 = 20;
    let allocations: u64 = run(async {
        let chain: Chain = Chain::new(LENGTH);
        lithia::flush().await;
        allocations::start();
        write_and_flush(&chain.source, 1..=ROUNDS).await;
        counted()
    });
    format!("chain: {} per run", per(allocations, LENGTH * ROUNDS))
}

/// Allocations per child run on a wide fan-out.
fn fan_out() -> String {
    const WIDTH: usize = 1_000;
    const ROUNDS: u64 = 20;
    let allocations: u64 = run(async {
        let source: SourceHandle<u64> = workloads::source(0);
        let children: Vec<Handle> = copies(&source, WIDTH);
        lithia::flush().await;
        allocations::start();
        write_and_flush(&source, 1..=ROUNDS).await;
        drop(children);
        counted()
    });
    format!("fan-out: {} per child run", per(allocations, WIDTH as u64 * ROUNDS))
}

/// Allocations per detached write, with one child that reruns.
fn detached_write() -> String {
    const WRITES: u64 = 2_000;
    let rt: tokio::runtime::Runtime = current_thread();
    // A task lithia did not start: each write is its own batch in the task's scope.
    let allocations: u64 = rt
        .block_on(rt.spawn(async {
            let source: SourceHandle<u64> = workloads::source(0);
            let child: Vec<Handle> = copies(&source, 1);
            lithia::flush().await;
            allocations::start();
            write_yielding(&source, 1..=WRITES).await;
            std::hint::black_box(*child[0].get());
            counted()
        }))
        .unwrap();
    format!("detached write with one child: {} per write", per(allocations, WRITES))
}

/// Allocations per creation of a top-level effect, first run included.
fn creation() -> String {
    const COUNT: usize = 2_000;
    let allocations: u64 = run(async {
        let a: SourceHandle<u64> = workloads::source(0);
        lithia::flush().await;
        allocations::start();
        let kept: Vec<Handle> = copies(&a, COUNT);
        lithia::flush().await;
        let allocations: u64 = counted();
        drop(kept);
        allocations
    });
    format!("creation: {} per derived node", per(allocations, COUNT as u64))
}

fn main() {
    let rows: [String; 4] = [chain(), fan_out(), detached_write(), creation()];
    println!("Allocations: {}", rows.join("; "));
}
