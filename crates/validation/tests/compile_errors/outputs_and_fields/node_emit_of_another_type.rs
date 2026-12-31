// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A body that emits its node's own value, `node`, as two types, as one that is not the node's own type, and ends with a
// value that is neither of the node's type nor `()` (spec §3.6, §3.7).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _two = node!(|n| {
        emit { node: *n.get() };
        emit { node: "hi" };
    });
    let _typed = node!(|n| -> u32 {
        emit { node: "hi" };
        let _: u32 = *n.get();
    });
    let _ends = node!(|n| {
        emit { node: *n.get() };
        "hi"
    });
    let _ends_async = node!(async |n| -> u32 {
        emit { node: *n.get() };
        Some(3u32)
    });
    let _block = node!(async {
        emit { node: 1u32 };
        "hi"
    });
}
