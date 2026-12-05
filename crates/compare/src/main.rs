// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs lithia-bench's cases on lithia and other Rust reactive libraries, measured by lithia-bench, and
//! writes each one's results: `lithia-compare [--out DIR] [--only LIB] [--case NAME] [--cpus N] [--fixed N]`.

mod dioxus;
mod leptos;
mod sycamore;

use lithia_bench::cases::{Case, Series};
use lithia_bench::harness::{self, Library, Options};
use lithia_bench::measure::environment::Build;
use lithia_bench::measure::{ALLOCATOR, Allocator, Stats};
use lithia_bench::workloads;

#[global_allocator]
static GLOBAL: Allocator = ALLOCATOR;

/// This binary's build, against its own lock file.
const BUILD: Build = Build { rustc: env!("COMPARE_RUSTC"), tokio: env!("COMPARE_VERSION_TOKIO") };

const LIBRARIES: [&Library; 4] = [&workloads::LIBRARY, &LEPTOS, &DIOXUS, &SYCAMORE];

const LEPTOS: Library = Library {
    name: "leptos",
    package: "reactive_graph",
    version: env!("COMPARE_VERSION_REACTIVE_GRAPH"),
    api: concat!(
        "ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores ",
        env!("COMPARE_VERSION_REACTIVE_STORES"),
        "'s ArcStore of a Vec, read by index"
    ),
    how: "on one thread; after each write every leaf is read, and memos recompute when read",
};

const DIOXUS: Library = Library {
    name: "dioxus",
    package: "dioxus-signals",
    version: env!("COMPARE_VERSION_DIOXUS_SIGNALS"),
    api: concat!(
        "Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores ",
        env!("COMPARE_VERSION_DIOXUS_STORES"),
        "'s Store of a Vec, read by index"
    ),
    how: "on one thread; process_events() after each write, then every leaf is read",
};

const SYCAMORE: Library = Library {
    name: "sycamore",
    package: "sycamore-reactive",
    version: env!("COMPARE_VERSION_SYCAMORE_REACTIVE"),
    api: "create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field",
    how: "on one thread; memos recompute as a write propagates, then every leaf is read",
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options: Options = Options::parse(&args, "docs/comparative", &BUILD);
    let workers: Option<usize> = options.workers;
    for library in LIBRARIES.into_iter().filter(|l: &&Library| options.runs(l.name)) {
        harness::write(
            &options,
            library,
            |case: &'static Case| -> Stats {
                match library.name {
                    "lithia" => workloads::run(case, workers),
                    "leptos" => leptos::run(case),
                    "dioxus" => dioxus::run(case),
                    "sycamore" => sycamore::run(case),
                    other => unreachable!("no library {other}"),
                }
            },
            |series: &'static Series, width: u64, rounds: u64| -> Stats {
                match (library.name, series.name) {
                    ("lithia", _) => workloads::point(series, width, rounds, workers),
                    ("leptos", "fields") => leptos::fields_series(width),
                    ("leptos", _) => leptos::parallel(width, rounds),
                    ("dioxus", "fields") => dioxus::fields_series(width),
                    ("dioxus", _) => dioxus::parallel(width, rounds),
                    ("sycamore", "fields") => sycamore::fields_series(width),
                    ("sycamore", _) => sycamore::parallel(width, rounds),
                    (other, _) => unreachable!("no library {other}"),
                }
            },
        );
    }
}
