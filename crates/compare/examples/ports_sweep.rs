// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A source of P ports with R readers per port, as ports (with the `ports` feature), projections or one
//! plain value (research/ports): `ports_sweep MODE VARIANT P K R ITERATIONS`; MODE `write` or `create`.

#[cfg(feature = "ports")]
use lithia::__private::Options;
use lithia::{DerivedNode, SourceNode, node};
use std::sync::atomic::{AtomicU64, Ordering};

/// Runs of every derived node, projections included.
static RUNS: AtomicU64 = AtomicU64::new(0);

fn ran<T>(value: T) -> T {
    RUNS.fetch_add(1, Ordering::Relaxed);
    value
}

type Cell = Vec<u64>;

#[cfg(feature = "ports")]
fn diff(old: &Cell, new: &Cell) -> u64 {
    old.iter().zip(new).enumerate().fold(0u64, |mask: u64, (port, (a, b)): (usize, (&u64, &u64))| {
        mask | (u64::from(a != b) << port)
    })
}

/// The value written at iteration `i`: ports `0..k` take new values, the others keep theirs.
fn written(i: u64, p: usize, k: usize) -> Cell {
    (0..p).map(|port: usize| -> u64 { if port < k { i * 64 + port as u64 } else { port as u64 } }).collect()
}

/// A built graph: the source and every node that must stay alive.
struct Graph {
    cell: SourceNode<Cell>,
    _projections: Vec<DerivedNode<u64>>,
    readers: Vec<DerivedNode<u64>>,
}

fn build(variant: &str, p: usize, r: usize, start: Cell) -> Graph {
    let cell: SourceNode<Cell> = match variant {
        #[cfg(feature = "ports")]
        "ports" => node!(start, __layer = move |o: Options<Cell>| o.ports(p, diff)),
        _ => node!(start),
    };
    let mut projections: Vec<DerivedNode<u64>> = Vec::new();
    let mut readers: Vec<DerivedNode<u64>> = Vec::with_capacity(p * r);
    for port in 0..p {
        #[cfg(feature = "ports")]
        let mask: u64 = 1 << port;
        let projection: Option<DerivedNode<u64>> =
            (variant == "projections").then(|| -> DerivedNode<u64> { node!(|cell| ran(cell.get()[*port])) });
        for k in 0..r as u64 {
            readers.push(match (variant, &projection) {
                #[cfg(feature = "ports")]
                ("ports", _) => node!(|cell| ran(cell.get()[*port] + *k), __layer = move |o: Options<u64>| o.reads(&[mask])),
                (_, Some(projection)) => node!(|projection| ran(*projection.get() + *k)),
                _ => node!(|cell| ran(cell.get()[*port] + *k)),
            });
        }
        projections.extend(projection);
    }
    Graph { cell, _projections: projections, readers }
}

async fn run(mode: &str, variant: &str, p: usize, k: usize, r: usize, iterations: u64) -> u64 {
    let mut seen: u64 = 0;
    if mode == "create" {
        for i in 1..=iterations {
            let graph: Graph = build(variant, p, r, written(i, p, p));
            lithia::flush().await;
            seen = seen.wrapping_add(graph.readers.first().map_or(0, |reader: &DerivedNode<u64>| *reader.get()));
            drop(graph);
            lithia::flush().await;
        }
        return seen;
    }
    let graph: Graph = build(variant, p, r, written(0, p, p));
    lithia::flush().await;
    for i in 1..=iterations {
        graph.cell.set(written(i, p, k));
        lithia::flush().await;
        seen = seen.wrapping_add(graph.readers.first().map_or(0, |reader: &DerivedNode<u64>| *reader.get()));
    }
    seen
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let number = |at: usize| -> usize { args[at].parse().expect("P, K, R and ITERATIONS are numbers") };
    let (mode, variant): (&str, &str) = (&args[1], &args[2]);
    let (p, k, r, iterations): (usize, usize, usize, u64) = (number(3), number(4), number(5), number(6) as u64);
    assert!(["write", "create"].contains(&mode), "no mode {mode}");
    let variants: &[&str] = if cfg!(feature = "ports") { &["ports", "projections", "plain"] } else { &["projections", "plain"] };
    assert!(variants.contains(&variant), "no variant {variant}");
    assert!((1..=64).contains(&p) && k <= p, "1 <= P <= 64 and K <= P");
    let mut builder: tokio::runtime::Builder = tokio::runtime::Builder::new_multi_thread();
    builder.worker_threads(1);
    let seen: u64 = ::lithia::__private::block_on_main(builder, run(mode, variant, p, k, r, iterations));
    println!("{seen} {}", RUNS.load(Ordering::Relaxed));
}
