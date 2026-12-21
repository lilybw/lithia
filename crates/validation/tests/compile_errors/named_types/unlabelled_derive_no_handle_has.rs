// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A derive `types!(…)` is given for every view, unlabelled, of a trait no handle can have is lithia's error at the
// trait, saying to put it on the values, which take it still (spec §4.3, §4.6).
use lithia::node;

lithia::types!(#[derive(PartialEq, Eq, Hash)], #[derive(PartialOrd, Ord, Default)]);

fn make() -> Rect {
    node!(pub w: u32 = 2)
}

fn compared<T: Ord + std::hash::Hash + Default>() {}

fn main() {
    let _ = make();
    compared::<RectDto>();
}
