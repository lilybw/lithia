// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Records the compiler and the locked versions of the compared crates for the results' metadata.

#[path = "../bench/build/recorded.rs"]
mod recorded;

const CRATES: [&str; 6] =
    ["reactive_graph", "reactive_stores", "dioxus-signals", "dioxus-stores", "sycamore-reactive", "tokio"];

fn main() {
    recorded::record("COMPARE", &CRATES);
}
