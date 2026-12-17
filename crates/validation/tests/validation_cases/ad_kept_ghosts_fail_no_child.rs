// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AD: a ghost under `disposed: MASK` or `PEND` fails no child, whatever its resilience (spec §9.2, §10.5).

use lithia::{DerivedNode, SourceNode, Status, node};

#[lithia::test]
async fn case_ad_kept_ghosts_fail_no_child() {
    let masked: SourceNode<i32> = node!(1, { disposed: MASK });
    let pending: SourceNode<i32> = node!(2, { disposed: PEND });
    let k: SourceNode<i32> = node!(10);
    let strict: DerivedNode<i32> =
        node!(|masked, pending, k| *masked.get() + *pending.get() + *k.get(), { resilience: NONE });
    lithia::flush().await;
    lithia::dispose(&masked);
    lithia::dispose(&pending); // `strict` survives through `k` (10.4)
    k.set(20);
    lithia::flush().await;
    assert_eq!(*strict.get(), 23); // both ghosts read their last values
    assert!(matches!(lithia::status(&strict), Status::Ready));
}
