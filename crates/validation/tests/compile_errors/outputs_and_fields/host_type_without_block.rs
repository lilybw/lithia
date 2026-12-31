// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// After the node's own type come outputs and a block, or a block: an expression is refused (spec §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _a = node!(|n| -> u32 *n.get() + 1);
}
