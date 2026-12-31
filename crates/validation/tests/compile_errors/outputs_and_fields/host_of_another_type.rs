// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A body whose value is not the node's own type, `|…| -> T`, synchronous or async (spec §3.7).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _sync = node!(|n| -> u32 (low) {
        emit { low: *n.get() };
        "hi"
    });
    let _async = node!(async |n| -> u32 (low) {
        emit { low: *n.get() };
        "hi"
    });
    let _plain = node!(|n| -> u64 { *n.get() });
}
