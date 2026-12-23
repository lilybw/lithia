// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field given by name whose binding says its node but not its value's type, as a derived node whose type
// is not written or an unsuffixed number, is refused at the field, saying where and how to write it (spec
// §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let doubled = node!(|n| *n.get() * 2);
    let five = 5;
    let pos: Pos = node!(y: doubled, z: five);
    let _ = pos;
}
