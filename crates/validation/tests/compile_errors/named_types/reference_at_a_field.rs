// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field given a reference to a node by name takes the node's handle, and holds a handle, not a reference:
// rustc refuses the reference at the field, which a clone mends (spec §4.3).
use lithia::{DerivedNode, SourceNode, node};

lithia::types!();

fn joined(n: &SourceNode<u32>, doubled: &DerivedNode<u32>) -> Pos {
    let pos: Pos = node!(n: n.clone(), doubled: doubled);
    pos
}

fn main() {
    let n: SourceNode<u32> = node!(1);
    let doubled: DerivedNode<u32> = node!(|n| *n.get() * 2);
    let _ = joined(&n, &doubled);
}
