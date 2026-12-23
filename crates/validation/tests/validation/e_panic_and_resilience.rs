// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case E: panic, recovery and resilience (spec §9).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_e_panic_and_resilience() {
    let n: SourceHandle<i32> = node!(1);
    let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get());
    let strict: DerivedHandle<i32> = node!(|inv| *inv.get() + 1, { resilience: NONE });
    let lenient: DerivedHandle<i32> = node!(|inv| *inv.get() + 2);
    lithia::flush().await;

    n.set(0); // integer division by zero panics
    lithia::flush().await;
    assert!(inv.node.state().get() == State::Failed);
    assert_eq!(*inv.get(), 100); // last successful value kept
    assert!(strict.node.state().get() == State::Failed);
    assert!(lenient.node.state().get() == State::Ready);

    n.set(4);
    lithia::flush().await;
    assert_eq!((*inv.get(), *strict.get()), (25, 26));
    assert!(strict.node.state().get() == State::Ready);
}
