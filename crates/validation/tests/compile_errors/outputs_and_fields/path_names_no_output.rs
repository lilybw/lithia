// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A dependency path that names no output (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (low, high) { emit { low: *n.get(), high: 0 } });
    let _c = node!(|b.middle| *b.middle.get());
}
