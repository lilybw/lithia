// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AA: `spawn_blocking` from a body (spec §7.4).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_aa_spawn_blocking_from_a_body() {
    let input: SourceHandle<u32> = node!(3);
    let result: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let work: DerivedHandle<()> = node!(async |input, result| {
        runs.update(|n: &u32| n + 1);
        let (n, out): (u32, SourceHandle<u32>) = (*input.get(), result.clone());
        lithia::spawn_blocking(move || out.set(n * n)).await.unwrap(); // one of this run's deliveries (spec §7.1)
    });
    lithia::testing::settled(&work).await;
    assert_eq!((*result.get(), *runs.get()), (9, 1)); // the write-back is attributed, so `work` is cut
}
