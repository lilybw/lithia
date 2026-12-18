// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Named types at run time: one site made many times and kept in collections, moved to tasks and threads with
//! their views, and types nested three deep, written by their paths from another module.

use lithia::node;

lithia::types!();

/// One `Row` per index, made at one site that runs once per turn of the loop.
pub fn rows(count: u32) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for i in 0..count {
        let row: Row = node!(pub x: u32 = i, pub y: u32 = |x| *x.get() * 10);
        out.push(row);
    }
    out
}

/// Sub-graphs nested three deep, one of the output form.
pub fn tree() -> Outer {
    let outer: Outer = node!(
        pub a: u8 = 1,
        pub mid: node!(
            pub b: u8 = 2,
            pub inner: node!(pub c: u8 = 3, pub d: u8 = |c| *c.get() + 1),
            pub split: |b|: u8 (pub lo: u8, pub hi: u8) {
                emit { lo: *b.get() % 2, hi: *b.get() / 2 };
                *b.get()
            },
        ),
    );
    outer
}
