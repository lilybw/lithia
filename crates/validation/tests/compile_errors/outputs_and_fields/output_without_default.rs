// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An output not seen emitted, without `init`, of a type without `Default` (spec §4.6).
use lithia::{SourceHandle, node};

#[derive(Clone, PartialEq)]
struct Meters(u32);

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b = node!(|n| (length) {
        if *n.get() > 0 {
            emit { length: Meters(*n.get()) };
        }
    });
}
