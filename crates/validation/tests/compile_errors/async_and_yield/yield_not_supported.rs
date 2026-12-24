// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `yield` in a body's own code, in every body form: derived, async, an async source block, a body with outputs,
// an async source block with outputs, a source node's body with outputs and a field (spec §4.6).
use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(3);
    let _direct: DerivedHandle<u32> = node!(|n| {
        for i in 1..=*n.get() {
            yield i;
        }
    });
    let _awaits: DerivedHandle<u32> = node!(async |n| {
        yield *n.get();
    });
    let _block: SourceHandle<u32> = node!(async {
        yield 1;
    });
    let _split = node!(|n| (low, high) {
        yield 0;
        emit { low: *n.get() % 10, high: *n.get() / 10 };
    });
    let _fed = node!((x { init: 0u32 }) async {
        yield 1;
        emit { x: 2 };
    });
    let _now = node!((y { init: 0u32 }) {
        yield 2;
        emit { y: 3 };
    });
    let _fields = node!(w: 2u32, area: |w| {
        yield *w.get();
    });
}
