// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AC: a ghost with a surviving child (spec §10.4).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_ac_ghost_with_a_surviving_child() {
    let kept: SourceHandle<i32> = node!(1);
    let doomed: SourceHandle<i32> = node!(10, { disposed: PEND });
    let both: DerivedHandle<i32> = node!(|kept, doomed| *kept.get() + *doomed.get());
    lithia::flush().await;
    lithia::dispose(&doomed); // `both` survives through `kept` (spec §10.4)
    lithia::flush().await;
    assert!(doomed.node.state().get() == State::Pending); // `PEND` shows a parent pending forever
    kept.set(2);
    lithia::flush().await;
    assert_eq!(*both.get(), 12); // the ghost still reads its last value
    assert!(both.node.state().get() == State::Ready); // a pending parent fails nobody
}
