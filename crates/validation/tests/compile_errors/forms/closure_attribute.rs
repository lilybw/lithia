// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _skipped: DerivedHandle<u32> = node!(#[cfg(any())] |n| *n.get());
}
