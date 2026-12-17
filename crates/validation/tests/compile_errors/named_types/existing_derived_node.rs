// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's field given an existing derived node is taken for a source, as a value is, and rustc
// refuses the derived node at the field (spec §4.3).
use lithia::{DerivedNode, SourceNode, node};

lithia::types!();

fn main() {
    let n: SourceNode<u32> = node!(1);
    let doubled: DerivedNode<u32> = node!(|n| *n.get() * 2);
    let pos: Pos = node!(x: u32 = 1, y: u32 = doubled);
    let _ = pos;
}
