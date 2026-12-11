// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Case CI: a dependency's read of a value that is not `Copy` is dereferenced like any other, so
// moving it out fails at the read; it is borrowed, cloned, or kept as a `Ref` by `.clone()` (spec
// §3.1).
use lithia::{node, DerivedNode, SourceNode};

fn shown(value: impl std::fmt::Display) -> String {
    value.to_string()
}

#[lithia::main]
async fn main() {
    let name: SourceNode<String> = node!(String::from("lithia"));
    let _bound: DerivedNode<String> = node!(|name| {
        let text: String = name.get();
        text
    });
    let _passed: DerivedNode<String> = node!(|name| shown(name.get()));
    let _returned: DerivedNode<String> = node!(|name| name.get());
}
