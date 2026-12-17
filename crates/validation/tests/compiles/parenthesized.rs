// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A value in parentheses is kept as it is, keyed or not, and compiles without warnings.
#![deny(warnings)]
use lithia::{node, DerivedNode, SourceNode};

fn answer() -> u32 {
    42
}

#[lithia::main]
async fn main() {
    let stored: SourceNode<fn() -> u32> = node!((answer));
    let _rows: DerivedNode<u32> = node!(|stored| {
        let _keyed: SourceNode<u32> = node!((7u32), { key: 1u32 });
        (*stored.get())()
    });
    lithia::flush().await;
}
