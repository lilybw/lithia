// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A visibility is for fields and outputs, not a node's option or an output's (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1, { pub equals: lithia::eq });
    let _b = node!(|n| (low { pub init: 0 }) { emit { low: *n.get() } });
}
