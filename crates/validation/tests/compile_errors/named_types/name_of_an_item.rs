// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A sub-graph named like an item of its module collides with it: `types!()` names both places, and the
// `node!` the item (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

#[allow(dead_code)]
struct Pos;

fn main() {
    let pos: Pos = node!(x: u32 = 1);
    let _ = pos;
}
