// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CG: an output is pending with `init`, or its type's default, until first emitted a different value, unless a
//! top-level `emit` makes it never pending; outputs share their node's failure, emitted or not (spec §3.7).

use lithia::{SourceHandle, State, node};

#[lithia::test]
async fn case_cg_an_output_is_pending_until_first_emitted() {
    let n: SourceHandle<u32> = node!(0);
    let g = node!(|n| (always, sometimes { init: 7u32 }, defaulted) {
        let v: u32 = *n.get();
        // Before the emits: they are writes, which land before a panic that comes after them (Case AE).
        assert!(v != 5, "five");
        emit { always: v };
        if v > 1 {
            emit { sometimes: v, defaulted: v };
        }
    });
    lithia::flush().await;
    assert!(g.always.node.state().get() == State::Ready);
    assert_eq!(*g.always.get(), 0);
    assert!(g.sometimes.node.state().get() == State::Pending);
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (7, 0));
    n.set(5); // the body panics: every output fails with it, emitted or not
    lithia::flush().await;
    for state in [g.always.node.state(), g.sometimes.node.state(), g.defaulted.node.state()] {
        assert_eq!(state.get(), State::Failed);
    }
    n.set(7); // `sometimes` is emitted its init: equal, so still pending
    lithia::flush().await;
    assert!(g.sometimes.node.state().get() == State::Pending);
    assert!(g.defaulted.node.state().get() == State::Ready);
    n.set(2);
    lithia::flush().await;
    assert!(g.sometimes.node.state().get() == State::Ready);
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (2, 2));
}
