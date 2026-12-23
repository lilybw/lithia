// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A struct literal returned from a body in braces reads as an output with a body (spec §4.6).
use lithia::{SourceHandle, node};

#[derive(Clone, Default)]
struct Point {
    x: u32,
    y: u32,
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _p = node!(|n| Point { x: *n.get(), y: 0 });
}
