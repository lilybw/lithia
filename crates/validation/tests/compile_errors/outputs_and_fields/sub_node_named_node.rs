// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field or an output named `node`, raw or not, which every handle reserves for its node (spec §3.3, §4.6).
use lithia::{SourceNode, node};

fn main() {
    let n: SourceNode<u32> = node!(1);
    let _fields = node!(node: 1u32, w: 2u32);
    let _raw = node!(w: 2u32, r#node: 3u32);
    let _outputs = node!(|n| (low, node) { emit { low: *n.get(), node: 2 } });
}
