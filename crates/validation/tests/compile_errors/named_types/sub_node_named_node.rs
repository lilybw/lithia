// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's field named `node`, which its type holds its host-node by (spec §3.3, §4.6).
use lithia::node;

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub node: u32 = 2);
    pos
}

fn main() {
    let _ = make();
}
