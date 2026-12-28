// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A value that is awaited outlives the body that emits it, so it owns what it uses; the body itself may borrow
// (spec §3.6).
use lithia::{SourceHandle, node};

async fn length(of: &str) -> usize {
    of.len()
}

fn main() {
    let name: String = String::from("a");
    let _there: SourceHandle<usize> = node!({ emit { node: name.len() } });
    let _borrows: SourceHandle<usize> = node!({ emit { node: length(&name) } });
}
