// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<Vec<u32>> = node!(vec![1, 2]);
    // The value's type decides whether the body is async, so it is known where the body ends: `collect`'s is not.
    let _doubled: DerivedHandle<Vec<u32>> = node!(|n| n.get().iter().map(|x: &u32| x * 2).collect());
}
