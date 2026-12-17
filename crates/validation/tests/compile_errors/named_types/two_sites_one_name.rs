// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Two sub-graphs of one module named alike collide: `types!()` names both places, and the later `node!` its
// rival (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn main() {
    let pos: Pos = node!(x: u32 = 1);
    let again: Pos = node!(y: u32 = 2);
    let _ = (pos, again);
}
