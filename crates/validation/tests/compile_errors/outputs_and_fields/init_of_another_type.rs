// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An `init` of another type than its output's, as written (spec §3.7).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b = node!(|n| (low: u32 { init: "none" }) {
        emit { low: *n.get() };
    });
}
