// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a benchmark's build script records for the results' metadata: the compiler, and crates' versions in the lock
//! file of the workspace being built. lithia-compare's build script takes this file too.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The nearest `Cargo.lock` at or above `dir`: the lock of the workspace this crate is built in.
fn lock_file(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().map(|d: &Path| d.join("Cargo.lock")).find(|lock: &PathBuf| lock.is_file())
}

/// Sets `<prefix>_RUSTC` to the compiler, and `<prefix>_VERSION_<CRATE>` to the locked version of each of `crates`,
/// `unknown` for one the lock lacks: `record("COMPARE", &["tokio"])` sets `COMPARE_VERSION_TOKIO`.
pub fn record(prefix: &str, crates: &[&str]) {
    let manifest: PathBuf = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let lock: Option<PathBuf> = lock_file(&manifest);
    if let Some(path) = &lock {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let text: String = lock.and_then(|path: PathBuf| std::fs::read_to_string(path).ok()).unwrap_or_default();
    for krate in crates {
        let named: String = format!("name = \"{krate}\"");
        let version: &str = text
            .lines()
            .skip_while(|line: &&str| *line != named)
            .find_map(|line: &str| line.strip_prefix("version = "))
            .map_or("unknown", |version: &str| version.trim_matches('"'));
        let key: String = krate.to_uppercase().replace('-', "_");
        println!("cargo:rustc-env={prefix}_VERSION_{key}={version}");
    }
    let rustc: String = std::env::var("RUSTC").unwrap_or_else(|_: std::env::VarError| "rustc".to_owned());
    let version: String = Command::new(rustc)
        .arg("-V")
        .output()
        .map(|out: std::process::Output| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default();
    println!("cargo:rustc-env={prefix}_RUSTC={version}");
}
