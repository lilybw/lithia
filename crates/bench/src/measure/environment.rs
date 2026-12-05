// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The environment results come from: the machine, the toolchain and the run, all detected where the
//! run happens and recorded beside the figures.

use crate::cpus;
use crate::measure;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// What a binary was built with, as its build script read it: the compiler and tokio's locked version.
pub struct Build {
    pub rustc: &'static str,
    pub tokio: &'static str,
}

/// lithia-bench's own build, against the lock file of the workspace it was built in.
pub const BUILD: Build = Build { rustc: env!("LITHIA_BENCH_RUSTC"), tokio: env!("LITHIA_BENCH_VERSION_TOKIO") };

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

/// The machine, toolchain and run these results come from, on `limit`'s CPUs of `logical`.
pub fn record(limit: Option<&cpus::Limit>, logical: usize, build: &Build) -> Value {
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
        "rustc": build.rustc,
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "allocator": measure::allocations::NAME,
        "tokio": build.tokio,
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
