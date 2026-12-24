// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case S: a loop through node creation is cut (spec §7.4).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_s_loop_through_creation() {
    let n: SourceHandle<u32> = node!(0);
    let _holder: DerivedHandle<Option<DerivedHandle<()>>> = node!(|n| { Some(node!(|n| n.update(|v: &u32| v + 1))) });
    lithia::flush().await; // returns: the child the rerun makes writes under the first child's lineage
    assert_eq!(*n.get(), 1);
}
