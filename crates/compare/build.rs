// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Records the compiler and the locked versions of the compared crates for the results' metadata.

use std::process::Command;

const CRATES: [&str; 7] = [
    "lithia-core",
    "reactive_graph",
    "reactive_stores",
    "dioxus-signals",
    "dioxus-stores",
    "sycamore-reactive",
    "tokio",
];

fn main() {
    println!("cargo:rerun-if-changed=Cargo.lock");
    let lock: String = std::fs::read_to_string("Cargo.lock").unwrap_or_default();
    let mut name: &str = "";
    for line in lock.lines() {
        if let Some(rest) = line.strip_prefix("name = ") {
            name = rest.trim_matches('"');
        } else if let Some(rest) = line.strip_prefix("version = ")
            && CRATES.contains(&name)
        {
            let key: String = name.to_uppercase().replace('-', "_");
            println!("cargo:rustc-env=COMPARE_VERSION_{key}={}", rest.trim_matches('"'));
        }
    }
    let rustc: String = std::env::var("RUSTC").unwrap_or_else(|_: std::env::VarError| "rustc".to_owned());
    let version: String = Command::new(rustc)
        .arg("-V")
        .output()
        .map(|out: std::process::Output| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default();
    println!("cargo:rustc-env=COMPARE_RUSTC={version}");
}
