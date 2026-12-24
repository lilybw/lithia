// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::rc::Rc;

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let shared: Rc<u32> = Rc::new(2);
    let _uses: DerivedHandle<u32> = node!(|n| *n.get() + **shared);
}
