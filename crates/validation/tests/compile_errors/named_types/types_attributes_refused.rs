// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `types!(…)` refuses `#[cfg]`, whose types' impls it writes apart from them, and a derive of `Default`, which no
// kind has; the other attributes still go on its types (spec §4.3, §4.6).
use lithia::{DTO, node};

lithia::types!(#[cfg(test)] #[derive(PartialEq, Default)]);

fn make() -> Rect {
    let rect: Rect = node!(pub w: u32 = 2);
    rect
}

fn compared<T: PartialEq>() {}

fn main() {
    let _ = make();
    compared::<Rect<DTO>>();
}
