// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Braces after a field's value hold its options: a struct literal goes in parentheses (spec §3.2, §4.6).
use lithia::{SourceHandle, node};

#[derive(Clone, Default, PartialEq)]
struct Point {
    x: u32,
}

mod shapes {
    #[derive(Clone, Default, PartialEq)]
    pub struct Empty {}
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _a = node!(p: Point { x: 1 }, y: 1u32);
    let _b = node!(p: Point = Point { x: *n.get() }, y: 1u32);
    let _c = node!(p: shapes::Empty {}, y: 1u32);
    let _d = node!(p: |n| Point { x: *n.get() }, y: 1u32);
    let _e = node!(p: (Point { x: 1 }), y: 1u32);
}
