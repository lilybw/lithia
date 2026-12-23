// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BT: a child failed through a parent that recovers unchanged is restored without running (spec §7.2, §9.2).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_bt_resilience_recovers_by_state() {
    let n: SourceHandle<i32> = node!(1);
    let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get(), { equals: lithia::eq });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let strict: DerivedHandle<i32> = node!(
        |inv| {
            runs.fetch_add(1, Ordering::SeqCst);
            *inv.get() + 1
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    n.set(0); // `inv` fails, and `strict` with it, without running
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Failed);
    n.set(1); // `inv` recovers to an equal value: only its state changed
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Ready);
    assert_eq!((*strict.get(), runs.load(Ordering::SeqCst)), (101, 1));
}
