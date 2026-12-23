// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CR: a node its parents keep failing keeps its failure while the causes stay the same failures, so its error
//! does not change and no reader of it reruns (spec §9.2).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, Failure, SourceHandle, State, node};

#[lithia::test]
async fn case_cr_failure_kept_while_causes_stay() {
    let n: SourceHandle<u32> = node!(1);
    let q: SourceHandle<u32> = node!(0);
    let failing: DerivedHandle<u32> = node!(|n| {
        let value: u32 = *n.get();
        assert!(value == 0, "the parent refuses {value}");
        value
    });
    let strict: DerivedHandle<u32> = node!(|failing, q| *failing.get() + *q.get(), { resilience: NONE });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let reader: DerivedHandle<bool> = node!(|strict.node.error() as error| {
        runs.fetch_add(1, Ordering::SeqCst);
        error.get().is_some()
    });
    lithia::flush().await;
    assert!(*reader.get(), "failed through its parent");
    let failure: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    let ran: u32 = runs.load(Ordering::SeqCst);
    for value in 1..=3 {
        q.set(value); // reaches the child, whose parent still fails with the same failure
        lithia::flush().await;
        assert_eq!(*strict.node.state().get(), State::Failed, "{value}");
    }
    let kept: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    assert!(matches!((&failure, &kept), (Some(was), Some(is)) if Arc::ptr_eq(was, is)), "the failure is kept");
    assert_eq!(runs.load(Ordering::SeqCst), ran, "the error's reader did not rerun for the same failure");
    // A different failure replaces it.
    n.set(2);
    lithia::flush().await;
    let changed: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    assert!(matches!((&failure, &changed), (Some(was), Some(is)) if !Arc::ptr_eq(was, is)));
    drop((n, reader));
}
