// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A trait `types!(…)` derives holds only where what the kind holds has it: a sub-graph's handles, and values of
// a type that lacks it, do not, so the type has none of it there (spec §4.3).
use lithia::{DTO, node};

lithia::types!(#[derive(PartialEq)]);

/// A value without `PartialEq`.
struct Opaque;

fn make() -> (Rect, Held) {
    let rect: Rect = node!(pub w: u32 = 2, pub h: u32 = 3);
    let held: Held = node!(pub opaque: Opaque = Opaque);
    (rect, held)
}

fn compared<T: PartialEq>() {}

fn main() {
    let _ = make();
    compared::<Rect<DTO>>();
    compared::<Rect>();
    compared::<Held<DTO>>();
}
