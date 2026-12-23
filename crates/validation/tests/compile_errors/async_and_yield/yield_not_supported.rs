// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `yield` in a body, wherever it stands: directly, nested, in a macro call, and in a body with outputs (spec §4.6).
use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(3);
    let _direct: DerivedHandle<u32> = node!(|n| {
        for i in 1..=*n.get() {
            yield i;
        }
    });
    let _nested: DerivedHandle<u32> = node!(async |n| {
        let inner = async {
            yield *n.get();
        };
        inner.await;
    });
    let _in_macro: DerivedHandle<Vec<u32>> = node!(|n| {
        let _ = vec![yield *n.get()];
    });
    let _block: SourceHandle<u32> = node!(async {
        yield 1;
    });
    let _split = node!(|n| (low, high) {
        yield 0;
        emit { low: *n.get() % 10, high: *n.get() / 10 };
    });
    let _now = node!((y { init: 0u32 }) {
        yield 2;
        emit { y: 3 };
    });
}
