// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A field written bare is read as `node!` reads its own input: sub-node paths, renames, plain parameters
//! and outputs, with a closure in parentheses stored as the value (spec §3.7).

use lithia::{DerivedNode, node};

#[lithia::main]
async fn main() {
    let pair = node!(x: 12u32, y: 2u32);
    let bare = node!(
        x1: |pair.x| *pair.x.get() + 1,
        y2: |pair.y as why| *why.get() * 2,
        both: |x1, y2| *x1.get() + *y2.get(),
        split: |pair.x| (low, high) {
            emit { low: *pair.x.get() % 10, high: *pair.x.get() / 10 };
        },
        kept: (|n: u32| n + 1),
    );
    let x1: &DerivedNode<u32> = &bare.x1;
    let both: &DerivedNode<u32> = &bare.both;
    let low: &DerivedNode<u32> = &bare.split.low;
    let _ = (x1, both, low, bare.kept.clone());
}
