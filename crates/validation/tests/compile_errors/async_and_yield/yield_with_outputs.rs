// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `yield` in a body with outputs: derived, async source and source (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _split = node!(|n| (low, high) {
        yield 0;
        emit { low: *n.get() % 10, high: *n.get() / 10 };
    });
    let _later = node!((x { init: 0u32 }) async {
        yield 1;
        emit { x: 2 };
    });
    let _now = node!((y { init: 0u32 }) {
        yield 2;
        emit { y: 3 };
    });
}
