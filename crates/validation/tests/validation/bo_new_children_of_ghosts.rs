// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BO: a new child of a ghost runs once, as it is written; with only ghosts for parents, it is a constant after
//! that (spec §10.5).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_bo_new_children_of_ghosts() {
    let frozen: SourceHandle<i32> = node!(5, { disposed: MASK });
    let doomed: SourceHandle<i32> = node!(7); // `disposed: FAIL`, the default
    let k: SourceHandle<i32> = node!(2);
    lithia::dispose(&frozen);
    lithia::dispose(&doomed);
    let late: DerivedHandle<i32> = node!(|frozen, k| *frozen.get() * *k.get());
    let strict: DerivedHandle<i32> = node!(|doomed, k| *k.get(), { resilience: NONE });
    let orphan: DerivedHandle<i32> = node!(|frozen| *frozen.get());
    lithia::flush().await;
    assert_eq!(*late.get(), 10); // the ghost's last value, frozen
    assert_eq!(strict.node.state().get(), State::Failed);
    match &*strict.node.error().get() {
        Some(failure) => assert_eq!(failure.causes[0].message, "parent disposed"),
        None => panic!("a failed node holds its failure"),
    }
    assert_eq!((*orphan.get(), *orphan.node.state().get()), (5, State::Ready));
    assert!(orphan.changes().next().await.is_none()); // a constant
}
