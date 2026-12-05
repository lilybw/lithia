// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CC: a node of fields: each field any `node!` form, a field naming the fields before it, and `node!(node!(b:
//! 5))` the same as `node!(b: 5)` (spec §3.7).

use lithia::{SourceNode, node};

/// A future for a field of Case CC.
async fn fetch(id: u32) -> u32 {
    id * 10
}

#[lithia::test]
async fn case_cc_fields_are_nodes_naming_the_fields_before_them() {
    let w: u32 = 100; // shadowed inside the fields by the field `w`
    let shared: SourceNode<u32> = node!(9);
    let rect = node!(
        w: 2u32,
        h: 3u32,
        area: node!(|w, h| *w.get() * *h.get()),
        loaded: node!(fetch(4), init = 0),
        given: shared.clone(),
    );
    assert_eq!(w, 100);
    lithia::test::settled(&rect.area).await;
    assert_eq!(*rect.area.get(), 6);
    rect.w.set(4);
    lithia::flush().await;
    assert_eq!(*rect.area.get(), 12);
    lithia::test::settled(&rect.loaded).await;
    assert_eq!(*rect.loaded.get(), 40);
    shared.set(10); // a field that is a node already is that node
    assert_eq!(*rect.given.get(), 10);
    let one = node!(node!(b: 5u32));
    assert_eq!(*one.b.get(), 5);
    one.b.set(6);
    assert_eq!(*one.b.get(), 6);
}
