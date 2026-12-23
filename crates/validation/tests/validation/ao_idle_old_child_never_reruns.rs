// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AO: an idle child on its creator's parent runs exactly once per change (spec §10.1).

use lithia::{SourceHandle, node};

use crate::common::bump;

#[lithia::test]
async fn case_ao_an_idle_old_child_never_runs_again() {
    let a: SourceHandle<u32> = node!(0);
    let inner_runs: SourceHandle<u32> = node!(0);
    node!(|a| {
        let _ = a.get();
        node!(|a| {
            let _ = a.get();
            inner_runs.update(bump);
        });
    });
    lithia::flush().await;
    assert_eq!(*inner_runs.get(), 1);
    for value in 1..=5u32 {
        a.set(value);
        lithia::flush().await;
        assert_eq!(*inner_runs.get(), value + 1, "the old child was freed before its task existed");
    }
}
