// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A `Ref` has an operator where a reference to its value has it, and no other: a `String` adds no
// number, and an unsigned number has no negation (spec §3.3).
use lithia::{SourceNode, node};

fn main() {
    let name: SourceNode<String> = node!("ada".to_string());
    let count: SourceNode<u32> = node!(3);
    let _ = name.get() + 1;
    let _ = -count.get();
}
