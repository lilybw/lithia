// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field given an unnamed sub-graph by name is refused at the field: its type has no name for the named
// type to hold, which its `let` can give it (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn main() {
    let plain = node!(a: 1u32);
    let pos: Pos = node!(p: plain);
    let _ = pos;
}
