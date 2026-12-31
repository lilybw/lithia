// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A dependency's type goes on a plain name, and is its handle's (spec §3.1, §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (low: u32) { emit { low: *n.get() } });
    let _b = node!(|split.low: u32| *split.low.get() + 1);
    let _d = node!(|n as m: SourceHandle<u32>| *m.get() + 1);
    let _c = node!(|n: u32| *n.get() + 1);
}
