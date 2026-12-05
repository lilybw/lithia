// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs the same cases on lithia and other Rust reactive libraries and writes, per library, the timings and
//! the environment: `lithia-compare [--out DIR] [--only LIB] [--case NAME] [--cpus N] [--fixed N]`.

mod cases;
mod cpus;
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
static ALLOCATOR: measure::Counting<mimalloc::MiMalloc> = measure::Counting(mimalloc::MiMalloc);

#[cfg(not(feature = "mimalloc"))]
#[global_allocator]
static ALLOCATOR: measure::Counting<std::alloc::System> = measure::Counting(std::alloc::System);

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
        api: "SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are value ports (spec §7.6)",
        how: "as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per \
              logical core; flush() after each write, then every leaf is read",
    },
    Library {
        name: "leptos",
        package: "reactive_graph",
        version: env!("COMPARE_VERSION_REACTIVE_GRAPH"),
        api: concat!(
            "ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores ",
            env!("COMPARE_VERSION_REACTIVE_STORES"),
            "'s ArcStore of a Vec, read by index"
        ),
        how: "on one thread; after each write every leaf is read, and memos recompute when read",
    },
    Library {
        name: "dioxus",
        package: "dioxus-signals",
        version: env!("COMPARE_VERSION_DIOXUS_SIGNALS"),
        api: concat!(
            "Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores ",
            env!("COMPARE_VERSION_DIOXUS_STORES"),
            "'s Store of a Vec, read by index"
        ),
        how: "on one thread; process_events() after each write, then every leaf is read",
    },
    Library {
        name: "sycamore",
        package: "sycamore-reactive",
        version: env!("COMPARE_VERSION_SYCAMORE_REACTIVE"),
        api: "create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field",
        how: "on one thread; memos recompute as a write propagates, then every leaf is read",
    },
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out: PathBuf = PathBuf::from(flag(&args, "--out").unwrap_or_else(|| "docs/comparative".to_owned()));
    let only: Option<String> = flag(&args, "--only");
    let case: Option<String> = flag(&args, "--case");
    // Limit the CPUs before any thread starts, so every later thread inherits the affinity.
    let machine: usize = cpus::allowed().len();
    let limit: Option<cpus::Limit> =
        flag(&args, "--cpus").map(|n: String| cpus::limit(n.parse::<usize>().expect("--cpus takes a number")));
    if let Some(n) = flag(&args, "--fixed") {
        measure::fix(n.parse::<u64>().expect("--fixed takes a number"));
    }
    let workers: Option<usize> = limit.as_ref().map(|l: &cpus::Limit| l.cpus.len());
    let environment: Value = environment(limit.as_ref(), machine);
    for library in LIBRARIES.iter().filter(|l: &&Library| only.as_deref().is_none_or(|o: &str| o == l.name)) {
        let mut results: Vec<Value> = Vec::new();
        for case in CASES.iter().filter(|c: &&Case| case.as_deref().is_none_or(|n: &str| n == c.name)) {
            let stats: Stats = match library.name {
                // The entry `#[lithia::main]` expands to: a lithia scope in `block_on` on a fresh runtime.
                "lithia" => ::lithia::__private::block_on_main(runtime(workers), lithia::run(case)),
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
                let stats: Stats = match series.name {
                    "fields" => fields(library.name, width, workers),
                    _ => parallel(library.name, width, rounds, workers),
                };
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

/// A store of `n` fields with a reader each, on one library.
fn fields(library: &str, n: u64, workers: Option<usize>) -> Stats {
    match library {
        "lithia" => ::lithia::__private::block_on_main(runtime(workers), lithia::fields_series(n)),
        "leptos" => leptos::fields_series(n),
        "dioxus" => dioxus::fields_series(n),
        "sycamore" => sycamore::fields_series(n),
        other => unreachable!("no library {other}"),
    }
}

/// `width` nodes that each do `rounds` of work, on one library.
fn parallel(library: &str, width: u64, rounds: u64, workers: Option<usize>) -> Stats {
    match library {
        "lithia" => ::lithia::__private::block_on_main(runtime(workers), lithia::parallel(width, rounds)),
        "leptos" => leptos::parallel(width, rounds),
        "dioxus" => dioxus::parallel(width, rounds),
        "sycamore" => sycamore::parallel(width, rounds),
        other => unreachable!("no library {other}"),
    }
}

fn report(library: &str, what: &str, stats: &Stats) {
    let tail: String = stats.tail.as_ref().map_or_else(String::new, |t: &measure::Tail| {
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
        "tail": stats.tail.as_ref().map(|t: &measure::Tail| json!({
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

/// A multi-threaded runtime builder, with `workers` worker threads when the run is limited.
fn runtime(workers: Option<usize>) -> tokio::runtime::Builder {
    let mut builder: tokio::runtime::Builder = tokio::runtime::Builder::new_multi_thread();
    if let Some(n) = workers {
        builder.worker_threads(n);
    }
    builder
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

/// The machine, toolchain and run these results come from, all detected where the run happens.
fn environment(limit: Option<&cpus::Limit>, logical: usize) -> Value {
    let unix: u64 = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d: std::time::Duration| d.as_secs());
    let machine: Machine = machine();
    let commit: Value = match var("GITHUB_SHA") {
        Value::Null => non_empty(output("git", &["describe", "--always", "--dirty", "--abbrev=12"])),
        sha => sha,
    };
    json!({
        "host": non_empty(output("hostname", &[])),
        "os": std::env::consts::OS,
        "os_version": non_empty(machine.os_version),
        "arch": std::env::consts::ARCH,
        "cpu": machine.cpu,
        "physical_cores": machine.physical_cores,
        "logical_cores": logical,
        "memory_bytes": machine.memory_bytes,
        "cpus": limit.map_or_else(|| cpus::allowed().len(), |l: &cpus::Limit| l.cpus.len()),
        "cpu_list": limit.map_or_else(cpus::allowed, |l: &cpus::Limit| l.cpus.clone()),
        "cpu_limit": limit.map_or("none", |l: &cpus::Limit| l.how),
        "fixed_iterations": measure::fixed(),
        "rustc": env!("COMPARE_RUSTC"),
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "allocator": if cfg!(feature = "mimalloc") { "mimalloc" } else { "system" },
        "tokio": env!("COMPARE_VERSION_TOKIO"),
        "runner_image": var("ImageOS"),
        "runner_image_version": var("ImageVersion"),
        "commit": commit,
        "run": var("GITHUB_RUN_ID"),
        "unix_time": unix,
    })
}

fn non_empty(text: String) -> Value {
    if text.is_empty() { Value::Null } else { Value::String(text) }
}

/// The value of a `/proc/cpuinfo` line naming `name`.
fn field(line: &str, name: &str) -> Option<String> {
    line.strip_prefix(name).map(|r: &str| r.trim_start_matches([' ', '\t', ':']).to_owned())
}

/// The trimmed line `at`, empty when there is none.
fn nth(lines: &[&str], at: usize) -> String {
    lines.get(at).copied().unwrap_or_default().to_owned()
}

/// What the operating system reports about the machine; a field it cannot tell is empty or `None`.
struct Machine {
    cpu: String,
    os_version: String,
    physical_cores: Option<u64>,
    memory_bytes: Option<u64>,
}

fn machine() -> Machine {
    match std::env::consts::OS {
        "linux" => {
            let cpuinfo: String = std::fs::read_to_string(Path::new("/proc/cpuinfo")).unwrap_or_default();
            // A physical core is a distinct pair of package and core id.
            let mut cores: std::collections::BTreeSet<(String, String)> = std::collections::BTreeSet::new();
            let mut package: String = String::new();
            for line in cpuinfo.lines() {
                if let Some(id) = field(line, "physical id") {
                    package = id;
                } else if let Some(id) = field(line, "core id") {
                    cores.insert((package.clone(), id));
                }
            }
            let release: String = std::fs::read_to_string(Path::new("/etc/os-release")).unwrap_or_default();
            let meminfo: String = std::fs::read_to_string(Path::new("/proc/meminfo")).unwrap_or_default();
            Machine {
                cpu: cpuinfo.lines().find_map(|l: &str| field(l, "model name")).unwrap_or_default(),
                os_version: release
                    .lines()
                    .find_map(|l: &str| l.strip_prefix("PRETTY_NAME=").map(|v: &str| v.trim_matches('"').to_owned()))
                    .unwrap_or_default(),
                physical_cores: if cores.is_empty() { None } else { Some(cores.len() as u64) },
                memory_bytes: meminfo.lines().find_map(|l: &str| {
                    l.strip_prefix("MemTotal:")
                        .and_then(|v: &str| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
                        .map(|kb: u64| kb * 1024)
                }),
            }
        }
        "macos" => Machine {
            cpu: output("sysctl", &["-n", "machdep.cpu.brand_string"]),
            os_version: format!("{} {}", output("sw_vers", &["-productName"]), output("sw_vers", &["-productVersion"]))
                .trim()
                .to_owned(),
            physical_cores: output("sysctl", &["-n", "hw.physicalcpu"]).parse::<u64>().ok(),
            memory_bytes: output("sysctl", &["-n", "hw.memsize"]).parse::<u64>().ok(),
        },
        "windows" => {
            // One PowerShell start for every field, with no double quotes to survive argument quoting.
            let script: &str = "$p = Get-CimInstance Win32_Processor; $o = Get-CimInstance Win32_OperatingSystem; \
                $c = Get-CimInstance Win32_ComputerSystem; \
                ($p | Select-Object -First 1).Name; $o.Caption + ' ' + $o.Version; \
                ($p | Measure-Object -Property NumberOfCores -Sum).Sum; $c.TotalPhysicalMemory";
            let text: String = output("powershell", &["-NoProfile", "-Command", script]);
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            Machine {
                cpu: nth(&lines, 0),
                os_version: nth(&lines, 1),
                physical_cores: nth(&lines, 2).parse::<u64>().ok(),
                memory_bytes: nth(&lines, 3).parse::<u64>().ok(),
            }
        }
        _ => Machine { cpu: String::new(), os_version: String::new(), physical_cores: None, memory_bytes: None },
    }
}
