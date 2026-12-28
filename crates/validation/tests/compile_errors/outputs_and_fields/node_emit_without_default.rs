// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A node's own value of a type without `Default` that its body may leave unemitted, and no `init`: a derived node
// always starts with one, a source node unless its block gives it one at once on every path (spec §3.7 rule 5, §4.4).
use lithia::{SourceHandle, node};

#[derive(Clone, PartialEq)]
struct Meters(u32);

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let far: bool = true;
    let _derived = node!(|n| {
        if n.get() > 3 {
            emit { node: Meters(*n.get()) };
        }
    });
    let _source = node!((length: u32) {
        if far {
            emit { node: Meters(1) };
        }
        emit { length: 1 };
    });
    // Shown until what it awaits is there, as in the shorthand below.
    let _awaited = node!({ emit { node: async { Meters(1) } } });
    let _shorthand = node!(async { Meters(1) });
}
