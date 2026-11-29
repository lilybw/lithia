// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs the same cases on lithia and other Rust reactive libraries and writes, per library, the
//! timings and the environment they were taken in: `lithia-compare [--out DIR] [--only LIB] [--case NAME]`.

mod cases;
mod dioxus;
mod leptos;
mod lithia;
mod measure;
mod sycamore;

use cases::{CASES, Case, SERIES, Series};
use measure::Stats;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// A compared library: its name, crate, version, the types used and how one iteration observes a write.
struct Library {
    name: &'static str,
    package: &'static str,
    version: &'static str,
    api: &'static str,
    how: &'static str,
}

const LIBRARIES: [Library; 4] = [
    Library {
        name: "lithia",
        package: "lithia-core",
        version: env!("COMPARE_VERSION_LITHIA_CORE"),
        api: "SourceNode and DerivedNode from node!",
        how: "as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per \
              logical core; flush() after each write, then every leaf is read",
    },
    Library {
        name: "leptos",
        package: "reactive_graph",
        version: env!("COMPARE_VERSION_REACTIVE_GRAPH"),
        api: "ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos",
        how: "on one thread; after each write every leaf is read, and memos recompute when read",
    },
    Library {
        name: "dioxus",
        package: "dioxus-signals",
        version: env!("COMPARE_VERSION_DIOXUS_SIGNALS"),
        api: "Signal and Memo in a VirtualDom with an empty app",
        how: "on one thread; process_events() after each write, then every leaf is read",
    },
    Library {
        name: "sycamore",
        package: "sycamore-reactive",
        version: env!("COMPARE_VERSION_SYCAMORE_REACTIVE"),
        api: "create_signal and create_selector in a root",
        how: "on one thread; memos recompute as a write propagates, then every leaf is read",
    },
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out: PathBuf = PathBuf::from(flag(&args, "--out").unwrap_or_else(|| "docs/comparative".to_owned()));
    let only: Option<String> = flag(&args, "--only");
    let case: Option<String> = flag(&args, "--case");
    let environment: Value = environment();
    for library in LIBRARIES.iter().filter(|l: &&Library| only.as_deref().is_none_or(|o: &str| o == l.name)) {
        let mut results: Vec<Value> = Vec::new();
        for case in CASES.iter().filter(|c: &&Case| case.as_deref().is_none_or(|n: &str| n == c.name)) {
            let stats: Stats = match library.name {
                // The entry `#[lithia::main]` expands to: a lithia scope in `block_on` on a fresh runtime.
                "lithia" => {
                    ::lithia::__private::block_on_main(tokio::runtime::Builder::new_multi_thread(), lithia::run(case))
                }
                "leptos" => leptos::run(case),
                "dioxus" => dioxus::run(case),
                "sycamore" => sycamore::run(case),
                other => unreachable!("no library {other}"),
            };
            report(library.name, case.name, &stats);
            results.push(json!({ "name": case.name, "what": case.what, "stats": timings(&stats) }));
        }
        let mut lines: Vec<Value> = Vec::new();
        for series in SERIES.iter().filter(|s: &&Series| case.as_deref().is_none_or(|n: &str| n == s.name)) {
            let mut points: Vec<Value> = Vec::new();
            for (x, width, rounds) in (series.points)() {
                let stats: Stats = parallel(library.name, width, rounds);
                report(library.name, &format!("{} {x}", series.name), &stats);
                points.push(json!({ "x": x, "nodes": width, "rounds": rounds, "stats": timings(&stats) }));
            }
            lines.push(json!({ "name": series.name, "what": series.what, "axis": series.axis, "points": points }));
        }
        let document: Value = json!({
            "schema": 1,
            "library": library.name,
            "package": library.package,
            "version": library.version,
            "api": library.api,
            "how": library.how,
            "environment": environment,
            "cases": results,
            "series": lines,
        });
        let dir: PathBuf = out.join(library.name);
        std::fs::create_dir_all(&dir).expect("the output folder");
        let file: PathBuf = dir.join(format!("{}.json", std::env::consts::OS));
        let text: String = serde_json::to_string_pretty(&document).expect("JSON") + "\n";
        std::fs::write(&file, text).unwrap_or_else(|e: std::io::Error| panic!("{}: {e}", file.display()));
    }
}

/// `width` nodes that each do `rounds` of work, on one library.
fn parallel(library: &str, width: u64, rounds: u64) -> Stats {
    match library {
        "lithia" => ::lithia::__private::block_on_main(
            tokio::runtime::Builder::new_multi_thread(),
            lithia::parallel(width, rounds),
        ),
        "leptos" => leptos::parallel(width, rounds),
        "dioxus" => dioxus::parallel(width, rounds),
        "sycamore" => sycamore::parallel(width, rounds),
        other => unreachable!("no library {other}"),
    }
}

fn report(library: &str, what: &str, stats: &Stats) {
    println!(
        "{library:9} {what:14} median {:>12.0} ns  (fastest {:.0}, slowest {:.0}; {} samples of {})",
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
    })
}

/// The value after `name` among the arguments.
fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a: &String| a == name).and_then(|at: usize| args.get(at + 1).cloned())
}

/// An environment variable as JSON, `null` when unset.
fn var(name: &str) -> Value {
    std::env::var(name).map_or(Value::Null, Value::String)
}

/// A command's trimmed standard output, empty when it cannot run.
fn output(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o: std::process::Output| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// The machine, toolchain and run these results come from.
fn environment() -> Value {
    let unix: u64 = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d: std::time::Duration| d.as_secs());
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpu": cpu(),
        "logical_cores": std::thread::available_parallelism().map_or(0, |n: std::num::NonZeroUsize| n.get()),
        "rustc": env!("COMPARE_RUSTC"),
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "allocator": if cfg!(feature = "mimalloc") { "mimalloc" } else { "system" },
        "tokio": env!("COMPARE_VERSION_TOKIO"),
        "runner_image": var("ImageOS"),
        "runner_image_version": var("ImageVersion"),
        "commit": var("GITHUB_SHA"),
        "run": var("GITHUB_RUN_ID"),
        "unix_time": unix,
    })
}

fn cpu() -> String {
    match std::env::consts::OS {
        "linux" => std::fs::read_to_string(Path::new("/proc/cpuinfo"))
            .unwrap_or_default()
            .lines()
            .find_map(|l: &str| {
                l.strip_prefix("model name").map(|r: &str| r.trim_start_matches([' ', '\t', ':']).to_owned())
            })
            .unwrap_or_default(),
        "macos" => output("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "windows" => output("powershell", &["-NoProfile", "-Command", "(Get-CimInstance Win32_Processor).Name"]),
        _ => String::new(),
    }
}
