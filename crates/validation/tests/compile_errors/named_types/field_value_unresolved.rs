// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field given by name whose binding says nothing of its node, its type not written either, is refused at
// the field, saying where the name is bound and how to write its handle (spec §4.3, §4.6).
use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

fn doubled(n: &SourceHandle<u32>) -> DerivedHandle<u32> {
    let n: SourceHandle<u32> = n.clone();
    node!(|n| *n.get() * 2)
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let made = doubled(&n);
    let pos: Pos = node!(x: 1u32, y: made, z: nowhere);
    let _ = pos;
}
