// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A `let` that names its sub-graph's or leaf's type needs the module's `types!()`, which defines it (spec
// §4.3, §4.6).
use lithia::node;

mod shapes {
    lithia::types!();
}

fn main() {
    let pos: Pos = node!(x: u32 = 1);
    let count: Count = node!(0u32);
    let _ = (pos, count);
}
