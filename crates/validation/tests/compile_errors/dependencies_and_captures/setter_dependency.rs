// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, Setter, SourceHandle};

fn main() {
    let s: SourceHandle<i32> = node!(1);
    let writer: Setter<i32> = s.setter();
    let _child: DerivedHandle<i32> = node!(|writer| 0);
}
