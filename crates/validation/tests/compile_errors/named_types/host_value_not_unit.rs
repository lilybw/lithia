// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's host-node holds `()` unless its type is written, so a body that ends with another
// value is refused at that value, saying how to type it (spec §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let till: Till = node!(|n| (coins: u32) {
        emit { coins: *n.get() };
        *n.get() + 1
    });
    let _ = till;
}
