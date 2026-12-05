// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Records the compiler, and lithia's and tokio's versions in the lock file of the workspace being
//! built, for the results' metadata.

use std::path::{Path, PathBuf};
use std::process::Command;

const CRATES: [&str; 2] = ["lithia-core", "tokio"];

/// The nearest `Cargo.lock` at or above `dir`: the lock of the workspace this crate is built in.
fn lock_file(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().map(|d: &Path| d.join("Cargo.lock")).find(|lock: &PathBuf| lock.is_file())
}

fn main() {
    let manifest: PathBuf = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let lock: Option<PathBuf> = lock_file(&manifest);
    if let Some(path) = &lock {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let text: String = lock.and_then(|path: PathBuf| std::fs::read_to_string(path).ok()).unwrap_or_default();
    let mut name: &str = "";
    let mut found: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("name = ") {
            name = rest.trim_matches('"');
        } else if let Some(rest) = line.strip_prefix("version = ")
            && CRATES.contains(&name)
            && !found.iter().any(|(n, _): &(String, String)| n == name)
        {
            found.push((name.to_owned(), rest.trim_matches('"').to_owned()));
        }
    }
    for krate in CRATES {
        let version: &str =
            found.iter().find(|(n, _): &&(String, String)| n == krate).map_or("unknown", |(_, v): &(String, String)| v);
        let key: String = krate.to_uppercase().replace('-', "_");
        println!("cargo:rustc-env=LITHIA_BENCH_VERSION_{key}={version}");
    }
    let rustc: String = std::env::var("RUSTC").unwrap_or_else(|_: std::env::VarError| "rustc".to_owned());
    let version: String = Command::new(rustc)
        .arg("-V")
        .output()
        .map(|out: std::process::Output| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default();
    println!("cargo:rustc-env=LITHIA_BENCH_RUSTC={version}");
}
