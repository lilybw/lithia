// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A cell of 8 ports with 4 readers each, as ports, as projections or as one plain value (research/ports):
//! `ports VARIANT CHANGE ITERATIONS`, VARIANT one of ports (with the `ports` feature), projections, plain.

#[cfg(feature = "ports")]
use lithia::__private::Options;
use lithia::{DerivedNode, SourceNode, node};
use std::sync::atomic::{AtomicU64, Ordering};

/// Runs of every derived node, projections included.
static RUNS: AtomicU64 = AtomicU64::new(0);

const PORTS: usize = 8;
const READERS: usize = 4;

type Cell = [u64; PORTS];

#[cfg(feature = "ports")]
fn diff(old: &Cell, new: &Cell) -> u64 {
    (0..PORTS).fold(0u64, |mask: u64, port: usize| mask | (u64::from(old[port] != new[port]) << port))
}

#[cfg(feature = "ports")]
fn ported(options: Options<Cell>) -> Options<Cell> {
    options.ports(PORTS, diff)
}

fn ran<T>(value: T) -> T {
    RUNS.fetch_add(1, Ordering::Relaxed);
    value
}

/// The value written at iteration `i`: port 0 alone changes, or every port does.
fn written(i: u64, all: bool) -> Cell {
    std::array::from_fn(|port: usize| -> u64 {
        if all || port == 0 { i + port as u64 } else { port as u64 }
    })
}

async fn run(variant: &str, all: bool, iterations: u64) -> u64 {
    let cell: SourceNode<Cell> = match variant {
        #[cfg(feature = "ports")]
        "ports" => node!(written(0, true), __layer = ported),
        _ => node!(written(0, true)),
    };
    let mut readers: Vec<DerivedNode<u64>> = Vec::with_capacity(PORTS * READERS);
    for port in 0..PORTS {
        #[cfg(feature = "ports")]
        let mask: u64 = 1 << port;
        let projection: Option<DerivedNode<u64>> =
            (variant == "projections").then(|| -> DerivedNode<u64> { node!(|cell| ran(cell.get()[*port])) });
        for k in 0..READERS as u64 {
            readers.push(match (variant, &projection) {
                #[cfg(feature = "ports")]
                ("ports", _) => {
                    node!(|cell| ran(cell.get()[*port] + *k), __layer = move |o: Options<u64>| o.reads(&[mask]))
                }
                (_, Some(projection)) => node!(|projection| ran(*projection.get() + *k)),
                _ => node!(|cell| ran(cell.get()[*port] + *k)),
            });
        }
    }
    lithia::flush().await;
    let mut seen: u64 = 0;
    for i in 1..=iterations {
        cell.set(written(i, all));
        lithia::flush().await;
        seen = seen.wrapping_add(*readers[0].get());
    }
    seen
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (variant, change, iterations): (String, String, u64) =
        (args[1].clone(), args[2].clone(), args[3].parse().expect("ITERATIONS is a number"));
    let variants: &[&str] = if cfg!(feature = "ports") { &["ports", "projections", "plain"] } else { &["projections", "plain"] };
    assert!(variants.contains(&variant.as_str()), "no variant {variant}");
    let mut builder: tokio::runtime::Builder = tokio::runtime::Builder::new_multi_thread();
    builder.worker_threads(1);
    let seen: u64 = ::lithia::__private::block_on_main(builder, run(&variant, change == "all", iterations));
    println!("{seen} {}", RUNS.load(Ordering::Relaxed));
}
