// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A glob import cannot be read from the file, so `types!()` brings its types in by a glob of its own: a type
// of the same name another glob brings in makes the name ambiguous where it is used, rustc's E0659 naming
// both imports, one of them `types!()` (spec §4.3, §4.6).
use lithia::node;

#[allow(dead_code)]
mod other {
    pub struct Bar;
    pub struct Pos;
}

#[allow(unused_imports)]
use other::*;

lithia::types!();

fn main() {
    let bar: Bar = node!(5u32);
    let pos: Pos = node!(x: u32 = 1);
    let _ = (bar, pos);
}
