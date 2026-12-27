// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::node;

fn main() {
    let _ = node!((a { init: 0 }) { emit { a: 1 } });
    // What the node or another output awaits is no wait of this one.
    let _ = node!((a: u32 { init: 0 }, b: u32) { emit { a: 1, b: async { 2 }, node: async { 3 } } }, { init: 0 });
    // Shown until its value is there, or where a path emits none.
    let _ = node!((a: u32 { init: 0 }, b: u32 { init: 0 }) {
        emit { a: async { 1 } };
        if std::env::args().len() > 1 {
            emit { b: 1 };
        }
    });
}
