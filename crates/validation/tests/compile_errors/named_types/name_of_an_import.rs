// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A name the module imports by name, as it is or renamed, is taken: a leaf or a sub-graph its `let` names
// so is an error at `types!()` and at the `node!`, naming both places (spec §4.3, §4.6).
use lithia::node;

#[allow(dead_code)]
mod other {
    pub struct Bar;
    pub struct Pos;
    pub struct Point;
}

#[allow(unused_imports)]
use other::{Bar, Point as Spot, Pos};

lithia::types!();

fn main() {
    let bar: Bar = node!(5u32);
    let pos: Pos = node!(x: u32 = 1);
    let spot: Spot = node!(y: 2u8);
    let _ = (bar, pos, spot);
}
