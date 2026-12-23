// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `emit` of a name that is not one of the node's outputs (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b = node!(|n| (low, high) {
        emit { low: *n.get(), middle: 0 };
    });
}
