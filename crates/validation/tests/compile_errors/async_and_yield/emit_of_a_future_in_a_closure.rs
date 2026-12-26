// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A closure cannot await, so an emit in one names no value that is awaited (spec §3.6).
use lithia::{SourceHandle, node};

async fn load(id: u32) -> u32 {
    id
}

fn main() {
    let _each: SourceHandle<u32> = node!({
        (0..3).for_each(|id: u32| emit { node: load(id) });
    });
}
