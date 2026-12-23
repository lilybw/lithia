// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A value in parentheses is kept as it is, keyed or not, and compiles without warnings.
#![deny(warnings)]
use lithia::{node, DerivedHandle, SourceHandle};

fn answer() -> u32 {
    42
}

#[lithia::main]
async fn main() {
    let stored: SourceHandle<fn() -> u32> = node!((answer));
    let _rows: DerivedHandle<u32> = node!(|stored| {
        let _keyed: SourceHandle<u32> = node!((7u32), { key: 1u32 });
        (*stored.get())()
    });
    lithia::flush().await;
}
