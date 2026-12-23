// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A dependency on a handle's `node` itself, or on a method of it other than `state()` and `error()` (spec §3.4, §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _itself = node!(|n.node| 0);
    let _value = node!(|n.node.get()| 0);
}
