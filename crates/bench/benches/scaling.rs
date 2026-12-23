// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How lithia's shared state behaves as threads are added, for the 8–64 cores it targets (spec §15). Run on purpose:
//! `cargo bench -p lithia-bench --bench scaling`; `--features mimalloc` swaps the allocator.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use lithia::SourceHandle;
use lithia_bench::measure::per;
use lithia_bench::workloads::baselines::{self, NodeBlocks};
use lithia_bench::workloads::graphs::{Chain, FanIn, copies};
use lithia_bench::workloads::lifetimes::{self, Drops};
use lithia_bench::workloads::{self, Handle, creation, lithia_task, write_and_flush, write_each};

#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The allocator the benchmark runs on, for its header.
const ALLOCATOR_NAME: &str = if cfg!(feature = "mimalloc") { "mimalloc" } else { "the system allocator" };

/// One benchmark across thread counts: a cell per count.
struct Scaling {
    name: &'static str,
    reads: &'static str,
    measure: fn(usize) -> String,
}

const BENCHES: &[Scaling] = &[
    Scaling {
        name: "last-handle",
        reads: "Last-handle drops on supported nodes, one per thread at once (no lock): per drop; flat is no contention",
        measure: last_handle_drops,
    },
    Scaling {
        name: "let-go",
        reads: "Each thread creates 2 000 effects support holds, then drops its hub at once: per creation / per drop, letting go and freeing, median (fastest–slowest)",
        measure: let_go,
    },
    Scaling {
        name: "let-go-10",
        reads: "Each thread drops a hub of 10 effects support holds, all at once: per drop, median (fastest–slowest thread)",
        measure: let_go_10,
    },
    Scaling {
        name: "let-go-100",
        reads: "The same with 100 effects per hub: per drop, median (fastest–slowest thread)",
        measure: let_go_100,
    },
    Scaling {
        name: "let-go-kept",
        reads: "2 000 effects per hub, each also reading an anchored source, so the drop lets go of none: per drop",
        measure: let_go_kept,
    },
    Scaling {
        name: "let-go-turns",
        reads: "2 000 effects per hub, the hubs dropped one at a time, so with that many graphs alive: per drop",
        measure: let_go_turns,
    },
    Scaling {
        name: "churn",
        reads: "Each thread creates a hub and 10 effects, flushes and drops the hub, 200 times: per cycle, median (fastest–slowest)",
        measure: churn,
    },
    Scaling {
        name: "create-source",
        reads: "Each thread creates 2 000 plain source nodes, then drops them: per creation / per free, median (fastest–slowest)",
        measure: create_source,
    },
    Scaling {
        name: "create-source-warm",
        reads: "The same, timing a second round on the heap the first freed: per creation / per free",
        measure: create_source_warm,
    },
    Scaling {
        name: "create-source-small",
        reads: "Rounds of 100 plain source nodes, which fit in L2, after one untimed: per creation / per free",
        measure: create_source_small,
    },
    Scaling {
        name: "create-shared",
        reads: "Each thread creates 2 000 effects on one hub all threads share: per creation, median (fastest–slowest)",
        measure: create_shared,
    },
    Scaling {
        name: "alloc",
        reads: "No lithia: each thread allocates and writes 2 000 nodes' blocks, of a plain source's sizes, then frees them unread: per node",
        measure: alloc,
    },
    Scaling {
        name: "alloc-touch",
        reads: "No lithia: the same, reading every cache line of a block before freeing it, as freeing a node does: per node",
        measure: alloc_touch,
    },
    Scaling {
        name: "alloc-warm",
        reads: "No lithia: alloc-touch, timing a second round on the heap the first freed: per node",
        measure: alloc_warm,
    },
    Scaling {
        name: "alloc-small",
        reads: "No lithia: alloc-touch in rounds of 100 nodes' blocks, which fit in L2, after one untimed: per node",
        measure: alloc_small,
    },
    Scaling {
        name: "counter",
        reads: "No lithia: each thread adds to one shared counter, as every creation does to NodeId's: per addition",
        measure: counter,
    },
    Scaling {
        name: "runtime",
        reads: "No lithia: each thread takes and drops the current runtime's handle, as every creation and free does: per pair",
        measure: runtime_handle,
    },
    Scaling {
        name: "clock",
        reads: "Writes to a node of each thread's own, all at once (the version clock): per write; flat is no contention",
        measure: clock,
    },
    Scaling {
        name: "readers",
        reads: "A 10-node chain rerun while that many threads read it (the value cells): per write",
        measure: readers,
    },
    Scaling {
        name: "fan-out",
        reads: "One write to 1 000 children on that many workers (runner tasks): per write; falls as workers help",
        measure: fan_out,
    },
    Scaling {
        name: "fan-in",
        reads: "64 writers into one join on that many workers (the scheduling locks): per write",
        measure: fan_in,
    },
    Scaling {
        name: "rebuild",
        reads: "A rerun rebuilding 100 children on that many workers (generations, drops): per rerun",
        measure: rebuild,
    },
];

fn runtime(threads: usize) -> tokio::runtime::Runtime {
    let mut builder: tokio::runtime::Builder = tokio::runtime::Builder::new_multi_thread();
    builder.worker_threads(threads).enable_all();
    if let Some(order) = pin_order() {
        // The workers start first; threads of the blocking pool, started later, stay unpinned.
        let started: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        builder.on_thread_start(move || {
            let index: usize = started.fetch_add(1, Ordering::Relaxed);
            if index < threads {
                core_affinity::set_for_current(order[index % order.len()]);
            }
        });
    }
    builder.build().unwrap()
}

/// The logical CPUs to pin worker threads to, in order: `LITHIA_BENCH_PIN=dense` takes them as numbered,
/// `spread` every other one first, which on most machines is one per physical core first.
fn pin_order() -> Option<Vec<core_affinity::CoreId>> {
    let mode: String = std::env::var("LITHIA_BENCH_PIN").ok()?;
    let cores: Vec<core_affinity::CoreId> = core_affinity::get_core_ids()?;
    match mode.as_str() {
        "dense" => Some(cores),
        "spread" => Some(cores.iter().step_by(2).chain(cores.iter().skip(1).step_by(2)).copied().collect()),
        _ => None,
    }
}

/// The median and the range of per-thread durations, each divided by `count`.
fn spread(mut each: Vec<Duration>, count: u64) -> String {
    each.sort_unstable();
    if each.is_empty() {
        return "-".to_string();
    }
    let median: Duration = each[each.len() / 2];
    if each.len() == 1 {
        return per(median, count);
    }
    format!("{} ({}–{})", per(median, count), per(each[0], count), per(each[each.len() - 1], count))
}

/// `LITHIA_BENCH_THREADS`, as `1,8,64`, or the powers of two up to this machine's parallelism and that count itself.
fn thread_counts() -> Vec<usize> {
    if let Ok(list) = std::env::var("LITHIA_BENCH_THREADS") {
        let counts: Vec<usize> =
            list.split(',').filter_map(|n: &str| n.trim().parse::<usize>().ok()).filter(|n: &usize| *n > 0).collect();
        if !counts.is_empty() {
            return counts;
        }
    }
    let cores: usize = std::thread::available_parallelism().map_or(4, |n: std::num::NonZeroUsize| n.get());
    let mut counts: Vec<usize> =
        std::iter::successors(Some(1usize), |n: &usize| Some(n * 2)).take_while(|n: &usize| *n < cores).collect();
    counts.push(cores);
    counts
}

/// The latency of a last-handle drop on a node support still holds, from `threads` bodies at once.
fn last_handle_drops(threads: usize) -> String {
    const DROPS: u64 = 100_000;
    let each: Duration = runtime(threads).block_on(lithia_task(lifetimes::last_handle_drops(threads, DROPS)));
    per(each, DROPS)
}

/// Each of `threads` tasks creates `watchers` effects support holds on a hub of its own, then drops
/// the hub as `drops` says: each task's time per creation and its drop's time, which includes freeing.
fn hubs(threads: usize, watchers: u64, kept: bool, drops: Drops) -> (Vec<Duration>, Vec<Duration>) {
    runtime(threads).block_on(lithia_task(lifetimes::hubs(threads, watchers, kept, drops)))
}

/// Each of `threads` tasks creates effects support holds on a hub of its own, then all drop their hubs.
fn let_go(threads: usize) -> String {
    const WATCHERS: u64 = 2_000;
    let (create, dropped): (Vec<Duration>, Vec<Duration>) = hubs(threads, WATCHERS, false, Drops::Together);
    let mean: Duration = create.iter().sum::<Duration>() / create.len().max(1) as u32;
    format!("{} / {}", per(mean, WATCHERS), spread(dropped, 1))
}

fn let_go_10(threads: usize) -> String {
    spread(hubs(threads, 10, false, Drops::Together).1, 1)
}

fn let_go_100(threads: usize) -> String {
    spread(hubs(threads, 100, false, Drops::Together).1, 1)
}

fn let_go_kept(threads: usize) -> String {
    spread(hubs(threads, 2_000, true, Drops::Together).1, 1)
}

fn let_go_turns(threads: usize) -> String {
    spread(hubs(threads, 2_000, false, Drops::Turns).1, 1)
}

/// Runs `body` on `threads` lithia tasks started together and returns each task's elapsed time.
fn on_tasks<F, Fut>(threads: usize, body: F) -> Vec<Duration>
where
    F: Fn(usize) -> Fut + Send + Sync + Clone + 'static,
    Fut: std::future::Future<Output = Duration> + Send + 'static,
{
    let rt: tokio::runtime::Runtime = runtime(threads);
    rt.block_on(lithia_task(async move {
        let times: Arc<Mutex<Vec<Duration>>> = Arc::new(Mutex::new(Vec::new()));
        let tasks: Vec<lithia::JoinHandle<()>> = (0..threads)
            .map(|index: usize| {
                let times: Arc<Mutex<Vec<Duration>>> = times.clone();
                let body: F = body.clone();
                lithia::spawn(async move {
                    let took: Duration = body(index).await;
                    times.lock().unwrap().push(took);
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        let times: Vec<Duration> = times.lock().unwrap().clone();
        times
    }))
}

/// Each task creates a hub and 10 effects on it, flushes and drops the hub, again and again.
fn churn(threads: usize) -> String {
    const CYCLES: u64 = 200;
    let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(threads));
    let each: Vec<Duration> = on_tasks(threads, move |_: usize| {
        let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
        async move {
            barrier.wait().await;
            let start: Instant = Instant::now();
            lifetimes::churn(CYCLES).await;
            start.elapsed()
        }
    });
    spread(each, CYCLES)
}

/// What each thread's rounds make and free: plain source nodes, or blocks shaped like their allocations.
#[derive(Clone, Copy)]
enum Made {
    Sources,
    Blocks { touch: bool },
}

/// Each thread's rounds: `nodes` a round, `warm` rounds untimed and then `timed` rounds timed.
#[derive(Clone, Copy)]
struct Rounds {
    nodes: u64,
    warm: u64,
    timed: u64,
}

/// 2 000 nodes a thread once, on the heap as earlier cells left it.
const COLD: Rounds = Rounds { nodes: 2_000, warm: 0, timed: 1 };
/// The same, timed on the heap a first round of as many freed.
const WARM: Rounds = Rounds { nodes: 2_000, warm: 1, timed: 1 };
/// 100 nodes a round, about 125 KB, which stay in L2 from round to round.
const SMALL: Rounds = Rounds { nodes: 100, warm: 1, timed: 20 };

/// Each task makes and frees `made` in `rounds`, all tasks starting each step together: per node made and
/// per node freed, median (fastest–slowest task).
fn made_and_freed(threads: usize, made: Made, rounds: Rounds) -> String {
    let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(threads));
    let frees: Arc<Mutex<Vec<Duration>>> = Arc::new(Mutex::new(Vec::new()));
    let freed: Arc<Mutex<Vec<Duration>>> = frees.clone();
    let each: Vec<Duration> = on_tasks(threads, move |_: usize| {
        let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
        let frees: Arc<Mutex<Vec<Duration>>> = frees.clone();
        async move {
            // Room for every round's handles or blocks, made before the clock starts.
            let (sources, shaped): (u64, u64) = match made {
                Made::Sources => (rounds.nodes, 0),
                Made::Blocks { .. } => (0, rounds.nodes),
            };
            let mut kept: Vec<SourceHandle<u64>> = Vec::with_capacity(sources as usize);
            let mut blocks: NodeBlocks = NodeBlocks::new(lithia::__private::NODE_ALLOCATIONS, shaped);
            let (mut making, mut freeing): (Duration, Duration) = (Duration::ZERO, Duration::ZERO);
            for round in 0..rounds.warm + rounds.timed {
                barrier.wait().await;
                let start: Instant = Instant::now();
                match made {
                    Made::Sources => kept.extend((0..rounds.nodes).map(workloads::source)),
                    Made::Blocks { .. } => blocks.fill(rounds.nodes, round),
                }
                let took: Duration = start.elapsed();
                barrier.wait().await;
                let start: Instant = Instant::now();
                match made {
                    Made::Sources => kept.clear(),
                    Made::Blocks { touch } => {
                        std::hint::black_box(blocks.free(touch));
                    }
                }
                if round >= rounds.warm {
                    making += took;
                    freeing += start.elapsed();
                }
            }
            frees.lock().unwrap().push(freeing);
            making
        }
    });
    let frees: Vec<Duration> = freed.lock().unwrap().clone();
    let count: u64 = rounds.nodes * rounds.timed;
    format!("{} / {}", spread(each, count), spread(frees, count))
}

/// Each task creates plain source nodes, which link to nothing, then drops them, which frees them.
fn create_source(threads: usize) -> String {
    made_and_freed(threads, Made::Sources, COLD)
}

fn create_source_warm(threads: usize) -> String {
    made_and_freed(threads, Made::Sources, WARM)
}

fn create_source_small(threads: usize) -> String {
    made_and_freed(threads, Made::Sources, SMALL)
}

/// Every task creates effects on one hub they all share.
fn create_shared(threads: usize) -> String {
    const WATCHERS: u64 = 2_000;
    let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(threads));
    let hub: SourceHandle<u64> = workloads::source(0);
    let each: Vec<Duration> = on_tasks(threads, move |_: usize| {
        let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
        let hub: SourceHandle<u64> = hub.clone();
        async move {
            barrier.wait().await;
            let start: Instant = Instant::now();
            lifetimes::supported(&hub, None, WATCHERS);
            start.elapsed()
        }
    });
    spread(each, WATCHERS)
}

/// No lithia: each task allocates and writes blocks shaped like plain source nodes' allocations, then frees them.
fn alloc(threads: usize) -> String {
    made_and_freed(threads, Made::Blocks { touch: false }, COLD)
}

fn alloc_touch(threads: usize) -> String {
    made_and_freed(threads, Made::Blocks { touch: true }, COLD)
}

fn alloc_warm(threads: usize) -> String {
    made_and_freed(threads, Made::Blocks { touch: true }, WARM)
}

fn alloc_small(threads: usize) -> String {
    made_and_freed(threads, Made::Blocks { touch: true }, SMALL)
}

/// No lithia: each task adds to one shared counter in a loop.
fn counter(threads: usize) -> String {
    const ADDS: u64 = 20_000;
    let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(threads));
    let each: Vec<Duration> = on_tasks(threads, move |_: usize| {
        let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
        async move {
            barrier.wait().await;
            let start: Instant = Instant::now();
            baselines::add_shared(ADDS);
            start.elapsed()
        }
    });
    spread(each, ADDS)
}

/// No lithia: each task clones the current runtime's handle and drops it, in a loop.
fn runtime_handle(threads: usize) -> String {
    const PAIRS: u64 = 20_000;
    let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(threads));
    let each: Vec<Duration> = on_tasks(threads, move |_: usize| {
        let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
        async move {
            barrier.wait().await;
            let start: Instant = Instant::now();
            baselines::runtime_handles(PAIRS);
            start.elapsed()
        }
    });
    spread(each, PAIRS)
}

/// Each of `threads` writers writes a node of its own, all starting together.
fn clock(threads: usize) -> String {
    const WRITES: u64 = 20_000;
    let rt: tokio::runtime::Runtime = runtime(threads);
    let total: Duration = rt.block_on(async move {
        let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(threads));
        let tasks: Vec<tokio::task::JoinHandle<Duration>> = (0..threads)
            .map(|_| {
                let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
                tokio::spawn(async move {
                    let node: SourceHandle<u64> = workloads::source(0);
                    barrier.wait().await;
                    let start: Instant = Instant::now();
                    write_each(&node, 1..=WRITES);
                    start.elapsed()
                })
            })
            .collect();
        let mut total: Duration = Duration::ZERO;
        for task in tasks {
            total += task.await.unwrap();
        }
        total
    });
    per(total / threads as u32, WRITES)
}

/// A chain of derived nodes rerun by writes while `threads` other threads read every node of it.
fn readers(threads: usize) -> String {
    const LENGTH: u64 = 10;
    const WRITES: u64 = 2_000;
    let rt: tokio::runtime::Runtime = runtime(2);
    rt.block_on(lithia_task(async move {
        let chain: Arc<Chain> = Arc::new(Chain::new(LENGTH));
        lithia::flush().await;
        let stop: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let started: Arc<Barrier> = Arc::new(Barrier::new(threads + 1));
        let reading: Vec<std::thread::JoinHandle<u64>> = (0..threads)
            .map(|_: usize| -> std::thread::JoinHandle<u64> {
                let (chain, stop, started): (Arc<Chain>, Arc<AtomicBool>, Arc<Barrier>) =
                    (chain.clone(), stop.clone(), started.clone());
                std::thread::spawn(move || -> u64 {
                    started.wait();
                    let mut sum: u64 = 0;
                    while !stop.load(Ordering::Relaxed) {
                        sum = sum.wrapping_add(chain.read_all());
                    }
                    sum
                })
            })
            .collect();
        started.wait();
        let start: Instant = Instant::now();
        write_and_flush(&chain.source, 1..=WRITES).await;
        let elapsed: Duration = start.elapsed();
        stop.store(true, Ordering::Relaxed);
        for reader in reading {
            std::hint::black_box(reader.join().unwrap());
        }
        assert_eq!(*chain.tail().get(), WRITES + LENGTH);
        per(elapsed, WRITES)
    }))
}

/// A source with 1 000 children, written on a runtime of `threads` workers.
fn fan_out(threads: usize) -> String {
    const WIDTH: usize = 1_000;
    const WRITES: u64 = 100;
    let rt: tokio::runtime::Runtime = runtime(threads);
    let elapsed: Duration = rt.block_on(lithia_task(async {
        let source: SourceHandle<u64> = workloads::source(0);
        let children: Vec<Handle> = copies(&source, WIDTH);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&source, 1..=WRITES).await;
        let elapsed: Duration = start.elapsed();
        drop(children);
        elapsed
    }));
    per(elapsed, WRITES)
}

/// 64 parents, each written from a task of its own, into a balanced tree of 8-way joins.
fn fan_in(threads: usize) -> String {
    const WRITES: u64 = 200;
    let rt: tokio::runtime::Runtime = runtime(threads);
    let (elapsed, parents): (Duration, u64) = rt.block_on(lithia_task(async {
        let fan_in: FanIn = FanIn::new();
        lithia::flush().await;
        let start: Instant = Instant::now();
        fan_in.write_from_tasks(WRITES).await;
        (start.elapsed(), fan_in.parents.len() as u64)
    }));
    per(elapsed, parents * WRITES)
}

/// A creator rebuilding 100 children on every rerun, on a runtime of `threads` workers.
fn rebuild(threads: usize) -> String {
    const CHILDREN: usize = 100;
    const ROUNDS: u64 = 50;
    let rt: tokio::runtime::Runtime = runtime(threads);
    let elapsed: Duration = rt.block_on(lithia_task(async {
        let tick: SourceHandle<u64> = workloads::source(0);
        let k: SourceHandle<u64> = workloads::source(0);
        creation::rebuilder(&tick, &k, CHILDREN);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&tick, 1..=ROUNDS).await;
        start.elapsed()
    }));
    per(elapsed, ROUNDS)
}

fn main() {
    // Cargo passes `--bench`; nothing else is read from the command line.
    let counts: Vec<usize> = thread_counts();
    let only: Option<String> = std::env::var("LITHIA_BENCH").ok();
    let cores: usize = std::thread::available_parallelism().map_or(0, |n: std::num::NonZeroUsize| n.get());
    println!(
        "Host: {} {}, {cores} hardware threads, {ALLOCATOR_NAME}{}. Threads per cell: {:?}. A plain source node's \
         allocations: {:?} bytes.\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::var("LITHIA_BENCH_PIN").map(|pin: String| format!(", pinned {pin}")).unwrap_or_default(),
        counts,
        lithia::__private::NODE_ALLOCATIONS
    );
    let header: Vec<String> = counts.iter().map(|n: &usize| n.to_string()).collect();
    println!("| Benchmark | {} | What a cell is |", header.join(" | "));
    println!("|---|{}---|", "---|".repeat(counts.len()));
    for bench in BENCHES {
        if only.as_deref().is_some_and(|list: &str| !list.split(',').any(|wanted: &str| wanted.trim() == bench.name)) {
            continue;
        }
        let cells: Vec<String> = counts.iter().map(|n: &usize| (bench.measure)(*n)).collect();
        println!("| {} | {} | {} |", bench.name, cells.join(" | "), bench.reads);
    }
}
