// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::node;

fn main() {
    let _ = node!({ emit { node: 1 } }, { init: 0 });
    // What another output awaits is no wait of the node's own.
    let _ = node!((a: u32) { emit { node: 1, a: async { 2 } } }, { init: 0 });
    let _ = node!((a: u32) { emit { a: 1 }; 2 }, { init: 0 });
}
