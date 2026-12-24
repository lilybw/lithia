// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A `Setter` is write-only, so it has no `Display`: printing the value would read it (spec §3.3).
use lithia::{Setter, SourceHandle, node};

fn main() {
    let count: SourceHandle<u32> = node!(0);
    let writer: Setter<u32> = count.setter();
    println!("{writer}");
}
