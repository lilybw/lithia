// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field given by name whose binding says nothing of its node, its type not written either, is refused at
// the field, saying where the name is bound and how to write its handle (spec §4.3, §4.6).
use lithia::{DerivedNode, SourceNode, node};

lithia::types!();

fn doubled(n: &SourceNode<u32>) -> DerivedNode<u32> {
    let n: SourceNode<u32> = n.clone();
    node!(|n| *n.get() * 2)
}

fn main() {
    let n: SourceNode<u32> = node!(1);
    let made = doubled(&n);
    let pos: Pos = node!(x: 1u32, y: made, z: nowhere);
    let _ = pos;
}
