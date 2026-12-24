// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BM: an option's value may be any expression of its type (spec §3.2).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_bm_computed_option_values() {
    let n: SourceHandle<i32> = node!(1);
    let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get());
    let policy: lithia::resilience::Resilience = lithia::resilience::NONE;
    let strict: DerivedHandle<i32> = node!(|inv| *inv.get(), { resilience: policy });
    let lenient: DerivedHandle<i32> =
        node!(|inv| *inv.get(), { resilience: if policy == NONE { COMPLETE } else { NONE } });
    lithia::flush().await;
    n.set(0); // `inv` fails
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Failed);
    assert!(lenient.node.state().get() == State::Ready);
}
