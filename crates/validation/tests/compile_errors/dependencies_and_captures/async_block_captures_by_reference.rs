// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An async source block sees its captures by reference: moving a handle out takes a clone.
use lithia::{node, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _block: SourceHandle<()> = node!(async {
        let _owned: SourceHandle<u32> = n; // error: expected `SourceHandle<u32>`, found `&SourceHandle<u32>`
    });
}
