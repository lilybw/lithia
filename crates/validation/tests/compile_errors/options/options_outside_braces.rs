// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Options written `name = value` or as bare flags, outside braces or inside them (spec §3.2, §4.6).
use lithia::{DerivedHandle, SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(0, equals = lithia::eq);
    let _a: DerivedHandle<u32> = node!(|n| *n.get() + 1, batches = WHOLE);
    let _b: DerivedHandle<u32> = node!(|n| *n.get(), key = 1u8, equals = |a: &u32, b: &u32| a == b);
    let _c: SourceHandle<u32> = node!(0, no_equals);
    let _d = node!(w: 2u32, h: 3u32, disposed = MASK);
    let _e = node!((low, high) {
        emit { low: 1u32, high: 2u32 };
    }, disposed = MASK);
    let _f: SourceHandle<u32> = node!(0, { equals = lithia::eq });
}
