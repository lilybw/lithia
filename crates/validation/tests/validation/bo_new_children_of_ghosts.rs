// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BO: a new child of a ghost behaves as a surviving child; with only ghosts for parents, it is one (spec §10.5).

use lithia::{DerivedNode, SourceNode, State, node};

#[lithia::test]
async fn case_bo_new_children_of_ghosts() {
    let frozen: SourceNode<i32> = node!(5, { disposed: MASK });
    let doomed: SourceNode<i32> = node!(7); // `disposed: FAIL`, the default
    let k: SourceNode<i32> = node!(2);
    lithia::dispose(&frozen);
    lithia::dispose(&doomed);
    let late: DerivedNode<i32> = node!(|frozen, k| *frozen.get() * *k.get());
    let strict: DerivedNode<i32> = node!(|doomed, k| *k.get(), { resilience: NONE });
    let orphan: DerivedNode<i32> = node!(|frozen| *frozen.get());
    lithia::flush().await;
    assert_eq!(*late.get(), 10); // the ghost's last value, frozen
    assert_eq!(strict.node.state().get(), State::Failed);
    match &*strict.node.error().get() {
        Some(failure) => assert_eq!(failure.causes[0].message, "parent disposed"),
        None => panic!("a failed node holds its failure"),
    }
    assert!(orphan.node.state().get() == State::Ghost); // as disposal would have made it
}
