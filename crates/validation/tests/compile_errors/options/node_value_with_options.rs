// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A node given as the value is that node, so options for a new node are refused (spec §3.1, §4.6).
use lithia::{SourceHandle, node};

#[lithia::main]
async fn main() {
    let a: SourceHandle<u32> = node!(1);
    let _same: SourceHandle<u32> = node!(a.clone(), { equals: |x: &u32, y: &u32| x == y });
}
