// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A visibility is for fields and outputs, not a dependency (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b = node!(|pub n| *n.get() + 1);
}
