// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Case CI: a dependency's read is the value, so a binding that keeps the `Ref` writes `.clone()`,
// a method call, which leaves the read as it is and clones the `Ref` (spec §3.1).
use lithia::{node, DerivedNode, Ref, SourceNode};

#[lithia::main]
async fn main() {
    let name: SourceNode<String> = node!(String::from("lithia"));
    let _kept: DerivedNode<usize> = node!(|name| {
        let kept: Ref<String> = name.get();
        kept.len()
    });
}
