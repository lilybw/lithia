// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A trait `types!(…)` derives is asked of each field of the structs it goes on: a value of a type that lacks it,
// and a sub-graph's handles, which have no `Hash`, labelled for their view, make the derive rustc's error at it
// (spec §4.3).
use lithia::node;

lithia::types!(Own: #[derive(Hash)], Dto: #[derive(PartialEq)]);

/// A value without `PartialEq`.
struct Opaque;

fn make() -> Held {
    let held: Held = node!(pub opaque: Opaque = Opaque);
    held
}

fn main() {
    let _ = make();
}
