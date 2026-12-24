// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let count: SourceHandle<u32> = node!(1);
    let _wrong: DerivedHandle<u32> = node!(|count: SourceHandle<i64>| 0);
}
