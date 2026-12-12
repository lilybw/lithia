// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Case CI: where a `Ref` can stand, a dependency's read is the `Ref`, as outside `node!`, so taking
// it as the value fails with rustc's error (spec §3.1).
use lithia::{node, DerivedNode, SourceNode};

fn double(value: u32) -> u32 {
    value * 2
}

#[lithia::main]
async fn main() {
    let count: SourceNode<u32> = node!(3u32);
    let _bound: DerivedNode<u32> = node!(|count| {
        let n: u32 = count.get();
        n
    });
    let _passed: DerivedNode<u32> = node!(|count| double(count.get()));
}
