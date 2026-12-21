// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs the harness's cases and series on lithia and writes their timings and the environment, as lithia-compare
//! does: `lithia-bench [--out DIR] [--only lithia] [--case NAME] [--cpus N] [--fixed N] [--counters]`.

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
    // Built with the `counters` feature, `--counters` also counts the events of letting go in each case.
    #[cfg(feature = "counters")]
    let counting: bool = args.iter().any(|a: &String| a == "--counters");
    #[cfg(feature = "counters")]
    if counting {
        lithia_bench::measure::counters::install();
    }
    harness::write(
        &options,
        &LIBRARY,
        |case: &'static lithia_bench::cases::Case| {
            #[cfg(feature = "counters")]
            let _ = lithia_bench::measure::counters::take();
            let stats: lithia_bench::measure::Stats = workloads::run(case, workers);
            #[cfg(feature = "counters")]
            if counting {
                println!("{}", lithia_bench::measure::counters::take().line(case.name));
            }
            stats
        },
        |series: &'static lithia_bench::cases::Series, width: u64, rounds: u64| {
            workloads::point(series, width, rounds, workers)
        },
    );
}
