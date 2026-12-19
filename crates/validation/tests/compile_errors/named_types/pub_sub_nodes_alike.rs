// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named type's trait names each `pub` sub-node's associated type in PascalCase: one whose name is `Self` there,
// and two whose names are one, are refused at `types!()`, and the type is not defined (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn main() {
    let pos: Pos = node!(pub a_b: u32 = 1, pub a__b: u32 = 2, pub self_: u8 = 3, _x: u8 = 4, pub x: u8 = 5);
    let _ = pos;
}
