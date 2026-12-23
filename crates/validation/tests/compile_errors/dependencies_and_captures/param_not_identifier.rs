// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let pair: SourceHandle<(i32, i32)> = node!((1, 2));
    let _sum: DerivedHandle<i32> = node!(|(a, b)| a + b);
    let _ = pair;
}
