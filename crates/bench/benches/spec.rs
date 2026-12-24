// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Benchmarks of spec §15: each prints what it measures and the decision it informs.
//! Run with `cargo bench -p lithia-bench`; numbers are indicative, not a regression gate.

#![allow(clippy::type_complexity)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use lithia::{DerivedHandle, SourceHandle};
use lithia_bench::measure::per;
use lithia_bench::workloads::baselines::{Inline, LockedLayers};
use lithia_bench::workloads::creation::{self, Edit, KeyedList, Printers};
use lithia_bench::workloads::graphs::{Chain, FanIn, Layers, Mesh, copies};
use lithia_bench::workloads::lifetimes::{self, watcher, watchers};
use lithia_bench::workloads::writes::{self, Driven};
use lithia_bench::workloads::{self, Handle, lithia_task, runtime, write_and_flush, write_each};

/// One result row.
struct Row {
    name: &'static str,
    result: String,
    informs: &'static str,
}

/// One task per run against running a cheap body inline (informs the fast path, spec §11.4 step 4).
fn spawn_overhead() -> Row {
    const LENGTH: u64 = 1_000;
    const ROUNDS: u64 = 20;
    let rt: tokio::runtime::Runtime = runtime(2);
    let elapsed: Duration = rt.block_on(lithia_task(async {
        let chain: Chain = Chain::new(LENGTH);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&chain.source, 1..=ROUNDS).await;
        assert_eq!(*chain.tail().get(), ROUNDS + LENGTH);
        start.elapsed()
    }));
    let bodies: Inline = Inline::new(LENGTH);
    let start: Instant = Instant::now();
    let mut total: u64 = 0;
    for round in 1..=ROUNDS {
        total = total.wrapping_add(bodies.run(round));
    }
    let inline: Duration = start.elapsed();
    std::hint::black_box(total);
    Row {
        name: "Spawn overhead",
        result: format!(
            "{} per run spawned vs {} per body inline",
            per(elapsed, ROUNDS * LENGTH),
            per(inline, ROUNDS * LENGTH)
        ),
        informs: "Whether the fast path (11.4 step 4) belongs in v0",
    }
}

/// Framing a region, per write in detached tasks and per batch in lithia tasks.
fn framing() -> Row {
    const WIDTH: usize = 1_000;
    const WRITES: u64 = 100;
    let rt: tokio::runtime::Runtime = runtime(2);
    let (fan, batched, detached): (Duration, Duration, Duration) = rt.block_on(lithia_task(async {
        let source: SourceHandle<u64> = workloads::source(0);
        let children: Vec<Handle> = copies(&source, WIDTH);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&source, 1..=WRITES).await;
        let fan: Duration = start.elapsed();
        drop(children);

        let narrow: SourceHandle<u64> = workloads::source(0);
        let _child: Vec<Handle> = copies(&narrow, 1);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_each(&narrow, 1..=WRITES); // one batch: delivered at the flush
        lithia::flush().await;
        let batched: Duration = start.elapsed();
        let detached_source: SourceHandle<u64> = narrow.clone();
        let start: Instant = Instant::now();
        tokio::spawn(async move {
            write_each(&detached_source, (1..=WRITES).map(|round: u64| round + 1_000)); // one batch per write
            lithia::flush().await;
        })
        .await
        .unwrap();
        (fan, batched, start.elapsed())
    }));
    Row {
        name: "Framing",
        result: format!(
            "fan-out of {WIDTH}: {} per write; {WRITES} writes: {} batched in a lithia task vs {} one batch per write",
            per(fan, WRITES),
            per(batched, 1),
            per(detached, 1)
        ),
        informs: "Whether framing needs caching, and batching advice (6.2)",
    }
}

/// Many parents releasing one join at once.
fn fan_in() -> Row {
    const WRITES: u64 = 200;
    let rt: tokio::runtime::Runtime = runtime(4);
    let (elapsed, runs, parents): (Duration, u64, u64) = rt.block_on(lithia_task(async {
        // A join over 64 parents, built as a balanced tree of 8-way joins.
        let fan_in: FanIn = FanIn::new();
        lithia::flush().await;
        let start: Instant = Instant::now();
        fan_in.write_from_tasks(WRITES).await;
        (start.elapsed(), fan_in.runs.load(Ordering::Relaxed), fan_in.parents.len() as u64)
    }));
    Row {
        name: "Fan-in contention",
        result: format!(
            "{} writes into a {parents}-parent join: {} per write, join ran {runs} times",
            parents * WRITES,
            per(elapsed, parents * WRITES)
        ),
        informs: "The lock design (11.4 step 1)",
    }
}

/// Parallel writes to independent nodes all take stamps from one clock.
fn clock_contention() -> Row {
    const WRITES: u64 = 20_000;
    let mut results: Vec<String> = Vec::new();
    for threads in [1usize, 2, 4] {
        let rt: tokio::runtime::Runtime = runtime(threads);
        let elapsed: Duration = rt.block_on(async {
            let start: Instant = Instant::now();
            let tasks: Vec<tokio::task::JoinHandle<()>> = (0..threads)
                .map(|_: usize| -> tokio::task::JoinHandle<()> {
                    tokio::spawn(async move {
                        let node: SourceHandle<u64> = workloads::source(0);
                        write_each(&node, 1..=WRITES);
                    })
                })
                .collect();
            for task in tasks {
                task.await.unwrap();
            }
            start.elapsed()
        });
        results.push(format!("{threads} writer(s): {} per write", per(elapsed, WRITES * threads as u64)));
    }
    Row {
        name: "Clock contention",
        result: results.join("; "),
        informs: "Falling back to one seen version per parent (5, 7.2)",
    }
}

/// Single-threaded propagation against recomputing under one global lock.
fn protocol_overhead() -> Row {
    const LAYERS: usize = 50;
    const ROUNDS: u64 = 200;
    let rt: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (lithia_time, nodes): (Duration, u64) = rt.block_on(lithia_task(async {
        let layers: Layers = Layers::new(LAYERS);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&layers.source, 1..=ROUNDS).await;
        std::hint::black_box(*layers.left.get());
        (start.elapsed(), layers.nodes())
    }));
    // Baseline: the same diamond chain recomputed in order under one global lock.
    let values: LockedLayers = LockedLayers::new(LAYERS);
    let start: Instant = Instant::now();
    for round in 1..=ROUNDS {
        values.recompute(round);
    }
    let baseline: Duration = start.elapsed();
    std::hint::black_box(values.last());
    Row {
        name: "Protocol overhead",
        result: format!(
            "{} per node run vs {} per node under a global lock (MV-RP measured 20–25% for its full machinery)",
            per(lithia_time, ROUNDS * nodes),
            per(baseline, ROUNDS * nodes)
        ),
        informs: "Whether lithia's subset of MV-RP is as cheap as expected (11.4)",
    }
}

/// Runs of an n-way binding mesh after one outside write, against the n² bound.
fn meshes() -> Row {
    let rt: tokio::runtime::Runtime = runtime(2);
    let mut results: Vec<String> = Vec::new();
    for n in [2usize, 3, 4, 6, 8] {
        let runs: u64 = rt.block_on(lithia_task(async move {
            let mesh: Mesh = Mesh::new(n);
            lithia::flush().await;
            mesh.runs.store(0, Ordering::Relaxed);
            mesh.nodes[0].set(7);
            lithia::flush().await;
            mesh.runs.load(Ordering::Relaxed)
        }));
        results.push(format!("n={n}: {runs} runs (n²={})", n * n));
    }
    Row {
        name: "Writer sets in meshes",
        result: results.join("; "),
        informs: "Whether accumulation needs tuning (7.4)",
    }
}

/// Per-item effects recreated on every run; each replaced value drops on the thread that replaced it.
fn drop_churn() -> Row {
    const ROWS: usize = 100;
    const RERUNS: u64 = 100;
    let rt: tokio::runtime::Runtime = runtime(2);
    let elapsed: Duration = rt.block_on(lithia_task(async {
        let printers: Printers = Printers::new(ROWS);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&printers.version, 1..=RERUNS).await;
        start.elapsed()
    }));
    Row {
        name: "Drop churn",
        result: format!("{ROWS} per-item effects recreated: {} per rerun", per(elapsed, RERUNS)),
        informs: "Batching drops (10.2, 10.3)",
    }
}

/// Typical rerun rates of a healthy graph under continuous input.
fn rerun_rates() -> Row {
    let rt: tokio::runtime::Runtime = runtime(2);
    let rate: f64 = rt.block_on(lithia_task(async {
        let driven: Driven = Driven::new();
        lithia::flush().await;
        let start: Instant = Instant::now();
        let mut round: u64 = 0;
        while start.elapsed() < Duration::from_millis(500) {
            round += 1;
            driven.input.set(round);
            lithia::flush().await;
        }
        driven.runs.load(Ordering::Relaxed) as f64 / start.elapsed().as_secs_f64()
    }));
    Row {
        name: "Rerun rates",
        result: format!(
            "one node driven as fast as flush allows: {rate:.0} runs/s (warning threshold default 50 000/s)"
        ),
        informs: "The default threshold for the rerun-rate warning (12, 17)",
    }
}

/// Clone and drop of an outside handle, which counts anchors beside its `Arc`, against a bare `Arc`.
fn handle_clone() -> Row {
    const COUNT: u64 = 2_000_000;
    let rt: tokio::runtime::Runtime = runtime(1);
    let (handle, bare, read): (Duration, Duration, Duration) = rt.block_on(async {
        let n: SourceHandle<u64> = workloads::source(0);
        let start: Instant = Instant::now();
        for _ in 0..COUNT {
            std::hint::black_box(n.clone());
        }
        let handle: Duration = start.elapsed();
        let arc: Arc<u64> = Arc::new(0);
        let start: Instant = Instant::now();
        for _ in 0..COUNT {
            std::hint::black_box(arc.clone());
        }
        let bare: Duration = start.elapsed();
        let start: Instant = Instant::now();
        for _ in 0..COUNT {
            std::hint::black_box(n.get());
        }
        (handle, bare, start.elapsed())
    });
    Row {
        name: "Handles",
        result: format!(
            "clone and drop {} with the anchoring count vs {} for a bare `Arc`; a read {}",
            per(handle, COUNT),
            per(bare, COUNT),
            per(read, COUNT)
        ),
        informs: "Whether the per-node token design is needed (10.1)",
    }
}

/// Creating effects without handles, which support holds, and one hub drop letting go of all of them.
fn creation_and_letting_go() -> Row {
    const COUNT: u64 = 10_000;
    let rt: tokio::runtime::Runtime = runtime(2);
    let (bound, held, let_go, freed): (Duration, Duration, Duration, Duration) = rt.block_on(lithia_task(async {
        let a: SourceHandle<u64> = workloads::source(0);
        let start: Instant = Instant::now();
        let kept: Vec<DerivedHandle<()>> = watchers(&a, COUNT);
        let bound: Duration = start.elapsed();
        lithia::flush().await;
        drop(kept);
        let hub: SourceHandle<u64> = workloads::source(0);
        let start: Instant = Instant::now();
        lifetimes::supported(&hub, None, COUNT);
        let held: Duration = start.elapsed();
        lithia::flush().await;
        let start: Instant = Instant::now();
        drop(hub); // its fall lets go of every watcher
        let let_go: Duration = start.elapsed();
        let hub: SourceHandle<u64> = workloads::source(0);
        let scoped: Vec<DerivedHandle<()>> =
            (0..COUNT).map(|_: u64| -> DerivedHandle<()> { watcher(&hub).scoped() }).collect();
        lithia::flush().await;
        let start: Instant = Instant::now();
        drop(scoped); // the same watchers freed by their handles, with nothing for support to let go of
        let freed: Duration = start.elapsed();
        drop(hub);
        (bound, held, let_go, freed)
    }));
    Row {
        name: "Creation and letting go",
        result: format!(
            "creating a bound effect {}, one held by support {}; dropping the hub's handle lets go of {} watchers and frees them in {}, against {} to free as many scoped watchers by their handles",
            per(bound, COUNT),
            per(held, COUNT),
            COUNT,
            per(let_go, 1),
            per(freed, 1)
        ),
        informs: "The cost of support at creation and of letting go of a hub's downstream (10.1)",
    }
}

/// A creator rebuilding `children` children on each of `rounds` reruns; the time of them all.
fn rebuilding(children: usize, rounds: u64) -> Duration {
    let rt: tokio::runtime::Runtime = runtime(2);
    rt.block_on(lithia_task(async move {
        let tick: SourceHandle<u64> = workloads::source(0);
        let k: SourceHandle<u64> = workloads::source(0);
        creation::rebuilder(&tick, &k, children);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&tick, 1..=rounds).await;
        start.elapsed()
    }))
}

/// A rerun that rebuilds its children: the release of the old generation, which frees it.
fn rebuild_children() -> Row {
    const CHILDREN: usize = 100;
    const ROUNDS: u64 = 50;
    let elapsed: Duration = rebuilding(CHILDREN, ROUNDS);
    Row {
        name: "Rebuilding children",
        result: format!("{CHILDREN} children rebuilt: {} per rerun", per(elapsed, ROUNDS)),
        informs: "Generations against value-held children (drop churn above; 6.2)",
    }
}

/// A list of 100 rows rerun with one kind of edit, with and without `key: row.id`: the time per list
/// rerun, children included.
fn keyed_list(keyed: bool, edit: Edit) -> Duration {
    const ROWS: u64 = 100;
    const ROUNDS: u64 = 50;
    let rt: tokio::runtime::Runtime = runtime(2);
    rt.block_on(lithia_task(async move {
        let mut list: KeyedList = KeyedList::new(ROWS, keyed);
        lithia::flush().await;
        let start: Instant = Instant::now();
        for _ in 0..ROUNDS {
            list.rerun(edit).await;
        }
        let elapsed: Duration = start.elapsed();
        drop(list);
        elapsed / ROUNDS as u32
    }))
}

/// Keyed rows against rows rebuilt on every list rerun, for four kinds of edit (spec §10.1, Keyed nodes).
fn keyed_rows() -> Row {
    let parts: Vec<String> = creation::EDITS
        .iter()
        .map(|(name, edit): &(&str, Edit)| {
            let rebuilt: Duration = keyed_list(false, *edit);
            let keyed: Duration = keyed_list(true, *edit);
            format!("{name}: {} rebuilt, {} keyed", per(rebuilt, 1), per(keyed, 1))
        })
        .collect();
    Row {
        name: "Keyed rows",
        result: format!("100 rows, per list rerun: {}", parts.join("; ")),
        informs: "What reclaiming children by key saves over rebuilding them (10.1, Keyed nodes)",
    }
}

/// The latency of a last-handle drop on a node support still holds, through the helper idiom
/// `helper(&x.accessor())`, on one thread and on two at once, which share no lock (spec §10.1).
fn last_handle_drops() -> Row {
    const DROPS: u64 = 100_000;
    let measure =
        |threads: usize| -> Duration { runtime(2).block_on(lithia_task(lifetimes::last_handle_drops(threads, DROPS))) };
    let one: Duration = measure(1);
    let two: Duration = measure(2);
    Row {
        name: "Last-handle drops",
        result: format!("{} per drop on one thread, {} on each of two", per(one, DROPS), per(two, DROPS)),
        informs: "The cost of a last-handle drop on a supported node, which takes no lock (10.1)",
    }
}

/// Values `equals` discards and replaced strings, which drop where they are let go rather than gathered.
fn discarded_values() -> Row {
    const ROUNDS: u64 = 2_000;
    const WRITES: u64 = 20_000;
    let rt: tokio::runtime::Runtime = runtime(2);
    let (runs, equal, strings): (Duration, Duration, Duration) = rt.block_on(lithia_task(async {
        let input: SourceHandle<u64> = workloads::source(0);
        let coarse: Handle = writes::coarse(&input);
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_and_flush(&input, 1..=ROUNDS).await; // the run's value equals the last one
        let runs: Duration = start.elapsed();
        std::hint::black_box(*coarse.get());
        let same: SourceHandle<u64> = writes::equal(5);
        let text: SourceHandle<String> = writes::text();
        lithia::flush().await;
        let start: Instant = Instant::now();
        write_each(&same, (0..WRITES).map(|_: u64| 5));
        let equal: Duration = start.elapsed();
        let start: Instant = Instant::now();
        writes::write_strings(&text, WRITES);
        let strings: Duration = start.elapsed();
        lithia::flush().await;
        (runs, equal, strings)
    }));
    Row {
        name: "Discarded values",
        result: format!(
            "a run whose value `equals` keeps: {} per write and flush; an equal write: {}; a `String` write: {}",
            per(runs, ROUNDS),
            per(equal, WRITES),
            per(strings, WRITES)
        ),
        informs: "Which drops run where they are let go rather than gathered (10.3)",
    }
}

/// One run creating many children: the creator's bookkeeping must stay linear.
fn wide_creation() -> Row {
    const CHILDREN: usize = 10_000;
    const ROUNDS: u64 = 5;
    let elapsed: Duration = rebuilding(CHILDREN, ROUNDS);
    Row {
        name: "Wide creation",
        result: format!(
            "one run creating {CHILDREN} children: {} per rerun, {} per child",
            per(elapsed, ROUNDS),
            per(elapsed, ROUNDS * CHILDREN as u64)
        ),
        informs: "Creation bookkeeping per run (10.1)",
    }
}

fn main() {
    let benches: [(&str, fn() -> Row); 15] = [
        ("spawn", spawn_overhead),
        ("framing", framing),
        ("fan-in", fan_in),
        ("clock", clock_contention),
        ("protocol", protocol_overhead),
        ("meshes", meshes),
        ("drop-churn", drop_churn),
        ("rerun-rates", rerun_rates),
        ("handles", handle_clone),
        ("creation", creation_and_letting_go),
        ("rebuild", rebuild_children),
        ("last-handle", last_handle_drops),
        ("keyed", keyed_rows),
        ("discarded", discarded_values),
        ("wide-creation", wide_creation),
    ];
    // `LITHIA_BENCH=spawn,clock` runs only those rows.
    let only: Option<String> = std::env::var("LITHIA_BENCH").ok();
    println!("| Benchmark | Result | Informs |");
    println!("|---|---|---|");
    for (name, bench) in benches {
        if only.as_deref().is_some_and(|list: &str| !list.split(',').any(|wanted: &str| wanted.trim() == name)) {
            continue;
        }
        let row: Row = bench();
        println!("| {} | {} | {} |", row.name, row.result, row.informs);
    }
}
