// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Without lithia's `linbo-access` feature a named type compiles without linbo's hook, and linbo's access module is
// not there to name (spec §4.3; §7.6, Access).
use lithia::node;

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub size: node!(pub w: u8 = 2));
    pos
}

lithia::__linbo_access!("f7dbae09");

fn main() {
    let _: fn() -> Pos = make;
}
