// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `key` on a node with outputs, a source node with outputs and a node of fields (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _split = node!(|n| (low, high) {
        emit { low: *n.get() % 10, high: *n.get() / 10 };
    }, { key: 1 });
    let _host = node!((a { init: 0u32 }) {
        emit { a: 1 };
    }, { key: 2 });
    let _fields = node!(w: 2u32, h: 3u32, { key: 3 });
}
