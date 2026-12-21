// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The comparison harness: its command line, the cases and series it runs on a library, and the
//! results it prints and writes, `OUT/<library>/<os>.json`, for lithia-bench's runner and lithia-compare.

use crate::cases::{
    BROAD, CASES, CREATE, Case, DEEP, DIAMONDS, ENGINE_CASES, FIELDS, PARALLEL, READERS, SERIES, Series, TREE, WORK,
};
use crate::cpus;
use crate::measure::environment::{self, Build};
use crate::measure::{self, Stats, Tail};
use serde_json::{Value, json};
use std::path::PathBuf;

/// A measured library: its name, crate, version, the types used and how one iteration observes a write.
pub struct Library {
    pub name: &'static str,
    pub package: &'static str,
    pub version: &'static str,
    pub api: &'static str,
    pub how: &'static str,
}

/// What the command line asks for: `[--out DIR] [--only LIB] [--case NAME] [--cpus N] [--fixed N]`.
pub struct Options {
    pub out: PathBuf,
    pub only: Option<String>,
    pub case: Option<String>,
    /// Worker threads for a library that starts its own, when `--cpus` limits the run.
    pub workers: Option<usize>,
    pub environment: Value,
    /// Whether lithia's own cases run too: lithia-bench's runner sets it, lithia-compare does not.
    pub engine_cases: bool,
}

impl Options {
    /// Reads the arguments, limits the CPUs and fixes the iterations they name; call before any thread starts.
    pub fn parse(args: &[String], out: &str, build: &Build) -> Options {
        let out: PathBuf = PathBuf::from(flag(args, "--out").unwrap_or_else(|| out.to_owned()));
        let only: Option<String> = flag(args, "--only");
        let case: Option<String> = flag(args, "--case");
        // Limit the CPUs before any thread starts, so every later thread inherits the affinity.
        let machine: usize = cpus::allowed().len();
        let limit: Option<cpus::Limit> =
            flag(args, "--cpus").map(|n: String| cpus::limit(n.parse::<usize>().expect("--cpus takes a number")));
        if let Some(n) = flag(args, "--fixed") {
            measure::fix(n.parse::<u64>().expect("--fixed takes a number"));
        }
        let workers: Option<usize> = limit.as_ref().map(|l: &cpus::Limit| l.cpus.len());
        let environment: Value = environment::record(limit.as_ref(), machine, build);
        Options { out, only, case, workers, environment, engine_cases: false }
    }

    /// Whether `--only` leaves `library` in.
    pub fn runs(&self, library: &str) -> bool {
        self.only.as_deref().is_none_or(|o: &str| o == library)
    }
}

/// The cases every library runs, the series, the sizes and how a case is timed, as `cases.json` holds them for
/// runners outside Rust, such as the Solid runner, to read.
pub fn cases_json() -> String {
    let cases: Vec<Value> = CASES.iter().map(|c: &Case| json!({ "name": c.name, "what": c.what })).collect();
    let series: Vec<Value> = SERIES
        .iter()
        .map(|s: &Series| -> Value {
            let points: Vec<Value> = (s.points)()
                .into_iter()
                .map(|(x, nodes, rounds): (u64, u64, u64)| json!({ "x": x, "nodes": nodes, "rounds": rounds }))
                .collect();
            json!({ "name": s.name, "what": s.what, "axis": s.axis, "points": points })
        })
        .collect();
    let sizes: Value = json!({
        "deep": DEEP,
        "broad": BROAD,
        "diamonds": DIAMONDS,
        "tree": TREE,
        "create": CREATE,
        "parallel": PARALLEL,
        "work": WORK,
        "fields": FIELDS,
        "readers": READERS,
    });
    let document: Value = json!({ "cases": cases, "series": series, "sizes": sizes, "timing": measure::timing() });
    serde_json::to_string_pretty(&document).expect("cases are JSON") + "\n"
}

/// Runs the chosen cases with `run` and series points with `point` (nodes, rounds) on `library`, then
/// writes its results.
pub fn write(
    options: &Options,
    library: &Library,
    mut run: impl FnMut(&'static Case) -> Stats,
    mut point: impl FnMut(&'static Series, u64, u64) -> Stats,
) {
    let chosen: Option<&str> = options.case.as_deref();
    let own: &[Case] = if options.engine_cases { &ENGINE_CASES } else { &[] };
    let mut results: Vec<Value> = Vec::new();
    for case in CASES.iter().chain(own).filter(|c: &&Case| chosen.is_none_or(|n: &str| n == c.name)) {
        let stats: Stats = run(case);
        report(library.name, case.name, &stats);
        results.push(json!({ "name": case.name, "what": case.what, "stats": timings(&stats) }));
    }
    let mut lines: Vec<Value> = Vec::new();
    for series in SERIES.iter().filter(|s: &&Series| chosen.is_none_or(|n: &str| n == s.name)) {
        let mut points: Vec<Value> = Vec::new();
        for (x, width, rounds) in (series.points)() {
            let stats: Stats = point(series, width, rounds);
            report(library.name, &format!("{} {x}", series.name), &stats);
            points.push(json!({ "x": x, "nodes": width, "rounds": rounds, "stats": timings(&stats) }));
        }
        lines.push(json!({ "name": series.name, "what": series.what, "axis": series.axis, "points": points }));
    }
    let document: Value = json!({
        "schema": 2,
        "library": library.name,
        "package": library.package,
        "version": library.version,
        "api": library.api,
        "how": library.how,
        "environment": options.environment,
        "cases": results,
        "series": lines,
    });
    let dir: PathBuf = options.out.join(library.name);
    std::fs::create_dir_all(&dir).expect("the output folder");
    let file: PathBuf = dir.join(format!("{}.json", std::env::consts::OS));
    let text: String = serde_json::to_string_pretty(&document).expect("JSON") + "\n";
    std::fs::write(&file, text).unwrap_or_else(|e: std::io::Error| panic!("{}: {e}", file.display()));
}

fn report(library: &str, what: &str, stats: &Stats) {
    let tail: String = stats.tail.as_ref().map_or_else(String::new, |t: &Tail| {
        format!("; p99 {:.0}, p99.9 {:.0}, slowest single {:.0}", t.p99_ns, t.p999_ns, t.max_ns)
    });
    let allocations: String = stats
        .allocations
        .map_or_else(String::new, |(n, bytes): (f64, f64)| format!("; {n:.1} allocations, {bytes:.0} B"));
    println!(
        "{library:9} {what:17} median {:>12.0} ns  (fastest {:.0}, slowest {:.0}; {} samples of {}{tail}{allocations})",
        stats.median_ns, stats.min_ns, stats.max_ns, stats.samples, stats.iterations
    );
}

fn timings(stats: &Stats) -> Value {
    json!({
        "median_ns": stats.median_ns,
        "min_ns": stats.min_ns,
        "max_ns": stats.max_ns,
        "samples": stats.samples,
        "iterations_per_sample": stats.iterations,
        "tail": stats.tail.as_ref().map(|t: &Tail| json!({
            "iterations": t.iterations,
            "p50_ns": t.p50_ns,
            "p99_ns": t.p99_ns,
            "p999_ns": t.p999_ns,
            "max_ns": t.max_ns,
        })),
        "allocations_per_iteration": stats.allocations.map(|(n, _): (f64, f64)| n),
        "allocated_bytes_per_iteration": stats.allocations.map(|(_, bytes): (f64, f64)| bytes),
    })
}

/// The value after `name` among the arguments.
fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a: &String| a == name).and_then(|at: usize| args.get(at + 1).cloned())
}
