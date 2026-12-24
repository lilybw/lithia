// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Options are one group in braces, the last argument (spec §3.2, §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let _a: SourceHandle<u32> = node!(0, { equals: lithia::eq }, 1);
    let _b: SourceHandle<u32> = node!(0, { no_equals }, { disposed: MASK });
    let _c: SourceHandle<u32> = node!(0, { no_equals }, disposed = MASK);
    let _d: SourceHandle<u32> = node!(0, 1, { no_equals });
}
