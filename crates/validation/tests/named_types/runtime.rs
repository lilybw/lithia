// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Named types at run time: one site made many times into collections, moved to tasks and threads with its views, types
//! nested three deep written by path from another module, and the sites their nodes' failures tell.

use lithia::{SourceHandle, node};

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
            pub split: |b| -> u8 (pub lo: u8, pub hi: u8) {
                emit { lo: *b.get() % 2, hi: *b.get() / 2 };
                *b.get()
            },
        ),
    );
    outer
}

/// A body's value, or a panic once `n` is above zero.
fn fails(n: u32) -> u32 {
    assert!(n == 0, "named-site-probe");
    n
}

/// A named sub-graph whose host-node, a field's node and a nested type's host-node fail once `n` is above zero,
/// and a named leaf that does too.
pub fn failing(n: &SourceHandle<u32>) -> (Failing, Held, Leafy) {
    let n: SourceHandle<u32> = n.clone();
    let failing: Failing = node!(|n| -> u32 (pub low: u32) {
        emit { low: 0 };
        fails(*n.get())
    });
    let held: Held = node!(pub x: u32 = |n| fails(*n.get()), pub inner: |n| -> u32 (pub high: u32) {
        emit { high: 0 };
        fails(*n.get())
    });
    let leafy: Leafy = node!(|n| -> u32 { fails(*n.get()) });
    (failing, held, leafy)
}
