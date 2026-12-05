// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CE: a node given as the value of `node!` is that node; in parentheses it is held as a value (spec §3.1).

use lithia::{DerivedNode, SourceNode, node};

#[lithia::test]
async fn case_ce_a_node_given_as_the_value_is_that_node() {
    let a: SourceNode<u32> = node!(1);
    let same: SourceNode<u32> = node!(a.clone());
    same.set(5);
    assert_eq!(*a.get(), 5);
    let held: SourceNode<SourceNode<u32>> = node!((a.clone()));
    assert_eq!(*held.get().get(), 5);
    let d: DerivedNode<u32> = node!(|a| *a.get() + 1);
    let also: DerivedNode<u32> = node!(d.clone());
    a.set(7);
    lithia::flush().await;
    assert_eq!((*d.get(), *also.get()), (8, 8));
}
