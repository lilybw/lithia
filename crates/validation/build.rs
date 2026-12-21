// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Writes the files the library includes from `OUT_DIR`, as a code generator would: one whose named sites the
//! including module's `types!()` defines, and one with its own (spec §4.3).

use std::path::PathBuf;

/// Named and unnamed sites, for the module that includes them to define the types of.
const GENERATED: &str = "/// A named sub-graph of a generated file.
pub fn made() -> Made {
    let made: Made = lithia::node!(pub a: u32 = 1);
    made
}

/// A named leaf of a generated file.
pub fn level() -> Level {
    let level: Level = lithia::node!(2u8);
    level
}

/// An unnamed sub-graph of a generated file: its name and node path.
pub fn unnamed() -> (&'static str, &'static str) {
    let made = lithia::node!(a: 1u32, b: 2u32);
    (made.node.site().name, made.node.site().path)
}
";

/// A named sub-graph whose file defines its own types.
const OWN: &str = "lithia::types!();

/// A named sub-graph of a generated file with a nested one.
pub fn own() -> Own {
    let own: Own = lithia::node!(pub a: u32 = 1, pub inner: lithia::node!(pub b: u8 = 2));
    own
}
";

fn main() {
    let out: PathBuf = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR").into();
    std::fs::write(out.join("generated.rs"), GENERATED).expect("generated.rs written");
    std::fs::write(out.join("generated_own.rs"), OWN).expect("generated_own.rs written");
    println!("cargo::rerun-if-changed=build.rs");
}
