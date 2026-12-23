// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `emit` in a body that declares no outputs (spec §4.6).
use lithia::{DerivedHandle, SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b: DerivedHandle<u32> = node!(|n| {
        emit { low: 0 };
        *n.get()
    });
}
