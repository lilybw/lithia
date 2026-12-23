// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A typed field whose value's binding says nothing of its node, as a function's result, is taken for a
// source node, as a value is; given a derived node, rustc refuses it at the field (spec §4.3).
use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

fn doubled(n: &SourceHandle<u32>) -> DerivedHandle<u32> {
    let n: SourceHandle<u32> = n.clone();
    node!(|n| *n.get() * 2)
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let made = doubled(&n);
    let pos: Pos = node!(x: u32 = 1, y: u32 = made);
    let _ = pos;
}
