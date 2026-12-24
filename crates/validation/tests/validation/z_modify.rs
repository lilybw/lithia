// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case Z: `modify` publishes a changed copy (spec §6.1).

use lithia::{DerivedHandle, Ref, SourceHandle, node};

#[lithia::test]
async fn case_z_modify() {
    let history: SourceHandle<Vec<u32>> = node!(Vec::new(), { equals: lithia::eq });
    let runs: SourceHandle<u32> = node!(0);
    let _watch: DerivedHandle<()> = node!(|history| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    let before: Ref<Vec<u32>> = history.get();
    history.modify(|v: &mut Vec<u32>| v.push(1));
    lithia::flush().await;
    assert_eq!(*history.get(), vec![1]);
    assert!(before.is_empty()); // a reader's old value never changes under it (spec §6.1)
    assert_eq!(*runs.get(), 2);
    history.modify(|_v: &mut Vec<u32>| {}); // an equal result propagates nothing (spec §6.4)
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}
