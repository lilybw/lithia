// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `types!(…)` refuses `#[cfg]`, whose types' impls it writes apart from them, and a derive of `Default` on a view of
// handles, which no handle has, unlabelled saying to put it on the values; the other attributes still go on their
// views, `Default` on the values' (spec §4.3, §4.6).
use lithia::node;

lithia::types!(#[cfg(test)] #[derive(Default)], Setter: #[derive(Default)], Dto: #[derive(PartialEq)]);

fn make() -> Rect {
    let rect: Rect = node!(pub w: u32 = 2);
    rect
}

fn compared<T: PartialEq + Default>() {}

fn main() {
    let _ = make();
    compared::<RectDto>();
}
