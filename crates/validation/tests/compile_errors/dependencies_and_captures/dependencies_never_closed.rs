// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Dependencies that never close with `|` (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _ = node!(|n);
}
