// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's host-node holds `()` unless its type is written, so its body emits no `node`; a source host-node
// has no place to write one (spec §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let till: Till = node!(|n| (coins: u32) {
        emit { coins: *n.get(), node: *n.get() + 1 };
    });
    let purse: Purse = node!((coins: u32) {
        emit { coins: 1, node: 2u32 };
    });
    let _ = (till, purse);
}
