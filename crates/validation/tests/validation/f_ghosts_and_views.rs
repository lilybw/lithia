// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case F: ghosts, and the views of a disposed node (spec §10.5).

use lithia::{Accessor, DerivedHandle, Setter, SourceHandle, node};

#[lithia::test]
async fn case_f_ghosts_and_views() {
    let s: SourceHandle<i32> = node!(1);
    let reader: Accessor<i32> = s.accessor();
    let writer: Setter<i32> = s.setter();
    let t: SourceHandle<i32> = node!(5, { disposed: MASK });
    let child: DerivedHandle<i32> = node!(|s| *s.get() * 2);
    // node!(|writer| 0) would not compile: `Setter` does not implement `Readable`
    lithia::flush().await;

    lithia::dispose(&s);
    lithia::dispose(&s); // second disposal does nothing
    assert!(reader.try_get().is_err());
    assert!(writer.try_set(2).is_err());
    lithia::flush().await;
    assert_eq!(*child.get(), 2); // it keeps its value, a constant now

    lithia::dispose(&t);
    assert_eq!(*t.get(), 5); // latest value stays readable
    assert!(t.try_set(6).is_err()); // writes fail under every policy
}
