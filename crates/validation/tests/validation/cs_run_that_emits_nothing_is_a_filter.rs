// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CS: a run that emits nothing leaves its node's value as it was and completes, so a body is a filter: a lookup
//! decides whether its parent's change goes any further, and a failure ends with the next run (spec §3.6).

use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use lithia::{DerivedHandle, SourceHandle, State, node};

use crate::common::{counter, runs};

/// Whether `id` is known, as a networked lookup would say.
async fn known(id: u32) -> bool {
    assert!(id != 13, "the lookup failed");
    id.is_multiple_of(2)
}

#[lithia::test]
async fn case_cs_run_that_emits_nothing_is_a_filter() {
    let id: SourceHandle<u32> = node!(2);
    let admitted: DerivedHandle<u32> = node!(|id| {
        if known(*id.get()).await {
            emit { node: *id.get() }
        }
    });
    let shown: Arc<AtomicU32> = counter();
    let _page: DerivedHandle<()> = node!(|admitted| {
        admitted.get();
        shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    lithia::testing::settled(&admitted).await;
    assert_eq!((*admitted.get(), runs(&shown)), (2, 1));

    id.set(3); // filtered: the value stays, and nothing downstream runs
    lithia::testing::settled(&admitted).await;
    assert_eq!((*admitted.get(), runs(&shown)), (2, 1));
    assert!(admitted.node.state().get() == State::Ready); // the run completed

    id.set(13); // a failure
    lithia::testing::settled(&admitted).await;
    assert!(admitted.node.state().get() == State::Failed);
    id.set(5); // a run that emits nothing is a success: it clears the failure
    lithia::testing::settled(&admitted).await;
    assert!(admitted.node.state().get() == State::Ready && admitted.node.error().get().is_none());

    id.set(4);
    lithia::testing::settled(&admitted).await;
    assert_eq!((*admitted.get(), runs(&shown)), (4, 2));
}
