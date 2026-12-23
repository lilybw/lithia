// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CC: a node of fields: each field any `node!` form, written bare or in `node!(…)`, a field naming the fields
//! before it, and `node!(node!(b: 5))` the same as `node!(b: 5)` (spec §3.7).

use lithia::{SourceHandle, node};

/// A future for a field of Case CC.
async fn fetch(id: u32) -> u32 {
    id * 10
}

#[lithia::test]
async fn case_cc_fields_are_nodes_naming_the_fields_before_them() {
    let w: u32 = 100; // shadowed inside the fields by the field `w`
    let shared: SourceHandle<u32> = node!(9);
    let rect = node!(
        w: 2u32,
        h: 3u32,
        area: node!(|w, h| *w.get() * *h.get()),
        loaded: node!(fetch(4), { init: 0 }),
        given: shared.clone(),
    );
    assert_eq!(w, 100);
    lithia::testing::settled(&rect.area).await;
    assert_eq!(*rect.area.get(), 6);
    rect.w.set(4);
    lithia::flush().await;
    assert_eq!(*rect.area.get(), 12);
    lithia::testing::settled(&rect.loaded).await;
    assert_eq!(*rect.loaded.get(), 40);
    shared.set(10); // a field that is a node already is that node
    assert_eq!(*rect.given.get(), 10);
    let one = node!(node!(b: 5u32));
    assert_eq!(*one.b.get(), 5);
    one.b.set(6);
    assert_eq!(*one.b.get(), 6);
    // Written bare, a field is read as `node!` reads its own input: sub-node paths, renames, outputs.
    let pair = node!(x: 12u32, y: 2u32);
    let bare = node!(
        x1: |pair.x| *pair.x.get() + 1,
        y2: |pair.y as why| *why.get() * 2,
        both: |x1, y2| *x1.get() + *y2.get(),
        split: |pair.x| (low, high) {
            emit { low: *pair.x.get() % 10, high: *pair.x.get() / 10 };
        },
        kept: (|n: u32| n + 1),
    );
    lithia::testing::settled(&bare.both).await;
    lithia::testing::settled(&bare.split).await;
    assert_eq!((*bare.x1.get(), *bare.y2.get(), *bare.both.get()), (13, 4, 17));
    assert_eq!((*bare.split.low.get(), *bare.split.high.get()), (2, 1));
    assert_eq!((*bare.kept.get())(1), 2); // parentheses store the closure, as `node!((f))` does
    pair.x.set(25);
    lithia::flush().await;
    assert_eq!((*bare.x1.get(), *bare.both.get()), (26, 30));
    assert_eq!((*bare.split.low.get(), *bare.split.high.get()), (5, 2));
}
