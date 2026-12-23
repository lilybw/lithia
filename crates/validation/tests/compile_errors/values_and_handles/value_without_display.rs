// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A handle displays only through a value that has `Display` (spec §3.3).
use lithia::{SourceHandle, node};

fn main() {
    let list: SourceHandle<Vec<u32>> = node!(vec![1, 2]);
    println!("{list}");
}
