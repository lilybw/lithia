// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field clones a handle given by reference, and nothing else: a reference to a value makes a source node of
// the reference, which rustc refuses at the value, and a reference to a readable that is no handle is an error
// at the value (spec §4.3, §4.6).
use lithia::{Readable, SourceHandle, node};

lithia::types!();

fn joined(start: u32, read: &dyn Readable<Value = u32>) -> Pos {
    let pos: Pos = node!(x: &start, y: u32 = read);
    pos
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _ = joined(1, &n);
}
