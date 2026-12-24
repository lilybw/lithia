// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An output named twice in its list, and twice in one `emit` (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b = node!(|n| (low, low) { emit { low: *n.get() } });
    let _c = node!(|n| (low, high) { emit { low: *n.get(), low: 0, high: 1 } });
}
