// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A node given as the value is that node; in parentheses it is held (spec §3.7).
use lithia::{SourceHandle, node};

#[lithia::main]
async fn main() {
    let a: SourceHandle<u32> = node!(1);
    let same: SourceHandle<u32> = node!(a.clone());
    let held: SourceHandle<SourceHandle<u32>> = node!((a.clone()));
    let one = node!(node!(b: 5u32));
    let _ = (same, held, one.b.clone());
}
