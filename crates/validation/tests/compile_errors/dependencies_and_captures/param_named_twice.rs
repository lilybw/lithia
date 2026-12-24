// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let a: SourceHandle<i32> = node!(1);
    let _twice: DerivedHandle<i32> = node!(|a, a| *a.get());
}
