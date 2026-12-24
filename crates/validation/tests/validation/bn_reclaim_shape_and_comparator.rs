// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BN: a reclaim needs the same policies, and takes the creation's comparator (spec §10.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_bn_reclaim_shape_and_comparator() {
    let config: SourceHandle<(bool, bool)> = node!((false, false)); // (non-resilient, compare by tens)
    let input: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let made: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|config| {
        let (strict, by_tens): (bool, bool) = *config.get();
        Some(node!(
            |input| {
                runs.fetch_add(1, Ordering::SeqCst);
                *input.get()
            },
            {
                key: 0u8,
                resilience: if strict { NONE } else { PARTIAL },
                equals: move |a: &u32, b: &u32| by_tens && a / 10 == b / 10,
            },
        ))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*made.get()).clone().unwrap();
    config.set((false, true)); // the same policies: reclaimed without a run, with the new comparator
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    input.set(5); // equal by tens, so the node keeps 0
    lithia::flush().await;
    assert_eq!((*first.get(), runs.load(Ordering::SeqCst)), (0, 2));
    config.set((true, true)); // another resilience: a new node takes the key, and runs
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 3);
}
