// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case A: nested creation and a write-back stop (spec §6.2, §7.4).

use lithia::{Accessor, DerivedHandle, SourceHandle, node};

// Must compile, add exactly one element, run the expansion once and leave callcount at 1.
#[lithia::test]
async fn case_a_nested_creation() {
    let array: SourceHandle<Vec<Accessor<i32>>> = node!(Vec::new());
    let callcount: SourceHandle<i32> = node!(0);

    let _expansion: DerivedHandle<()> = node!(|array| {
        callcount.update(|n: &i32| n + 1);
        let c: SourceHandle<i32> = node!(42);
        println!("expansion memo run {}", callcount.get()); // prints 1: bodies see their own writes
        array.update(|old: &Vec<Accessor<i32>>| {
            // applied; `_expansion` itself is cut (spec §7.4)
            let mut v: Vec<Accessor<i32>> = old.clone();
            v.push(c.accessor());
            v
        });
    });

    array.set(Vec::new());
    lithia::flush().await;

    assert_eq!(*callcount.get(), 1);
    assert_eq!(array.get().len(), 1);
}
