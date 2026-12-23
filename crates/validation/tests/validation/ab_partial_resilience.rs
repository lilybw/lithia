// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AB: `resilience: PARTIAL` fails only when every parent has failed (spec §9.2).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_ab_partial_resilience() {
    let a: SourceHandle<i32> = node!(1);
    let b: SourceHandle<i32> = node!(1);
    let inv_a: DerivedHandle<i32> = node!(|a| 100 / *a.get());
    let inv_b: DerivedHandle<i32> = node!(|b| 100 / *b.get());
    let sum: DerivedHandle<i32> = node!(|inv_a, inv_b| *inv_a.get() + *inv_b.get(), { resilience: PARTIAL });
    lithia::flush().await;
    a.set(0); // one parent fails
    lithia::flush().await;
    assert!(sum.node.state().get() == State::Ready);
    b.set(0); // now every parent has
    lithia::flush().await;
    assert!(sum.node.state().get() == State::Failed);
}
