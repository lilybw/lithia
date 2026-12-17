// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's type is defined among its module's items, where a function's generic parameter is
// not in scope: `types!()` names the parameter, its function and the site (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn make<T: Clone + Send + Sync + PartialEq + 'static>(value: T) {
    let pos: Pos = node!(x: T = value);
    let _ = pos;
}

fn main() {
    make(1u32);
}
