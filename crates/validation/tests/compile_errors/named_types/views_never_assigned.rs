// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named type's views of handles read their `node` and sub-nodes and never assign them: no assignment or swap parts
// a sub-node from its host, a nested sub-graph's included (spec §4.3).
use lithia::node;

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub size: node!(pub w: u8 = 2));
    pos
}

fn main() {
    let (mut a, mut b): (Pos, Pos) = (make(), make());
    a.x = node!(5u32);
    a.size.w = node!(6u8);
    std::mem::swap(&mut a.node, &mut b.node);
}
