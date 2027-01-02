// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs the harness's cases and series on lithia and writes their timings and the environment, as lithia-compare
//! does: `lithia-bench [--out DIR] [--only lithia] [--case NAME] [--cpus N] [--fixed N]`.

use lithia_bench::harness::{self, Options};
use lithia_bench::measure::environment::BUILD;
use lithia_bench::measure::{ALLOCATOR, Allocator};
use lithia_bench::workloads::{self, LIBRARY};

#[global_allocator]
static GLOBAL: Allocator = ALLOCATOR;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options: Options = Options::parse(&args, "target/bench", &BUILD);
    options.engine_cases = true;
    if !options.runs(LIBRARY.name) {
        eprintln!("lithia-bench runs lithia only; lithia-compare runs the other libraries");
        std::process::exit(2);
    }
    let workers: Option<usize> = options.workers;
    harness::write(
        &options,
        &LIBRARY,
        |case: &'static lithia_bench::cases::Case| workloads::run(case, workers),
        |series: &'static lithia_bench::cases::Series, width: u64, rounds: u64| {
            workloads::point(series, width, rounds, workers)
        },
    );
}
