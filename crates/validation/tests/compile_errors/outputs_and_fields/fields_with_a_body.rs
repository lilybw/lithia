// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A node of fields given a body of its own (spec §4.6).
use lithia::node;

fn main() {
    let _r = node!((w: 2u32, h: 3u32) {
        emit { w: 4 };
    });
}
