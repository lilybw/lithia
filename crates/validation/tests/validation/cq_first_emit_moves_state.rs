// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CQ: an output's first emit moves its state from `Pending` to `Ready`, whatever its host-node's state, so a
//! reader of the output's state reruns then (spec §3.4, §4.7).

use lithia::{DerivedHandle, SourceHandle, State, node};

fn nonzero(value: u32) -> Option<u32> {
    (value != 0).then_some(value)
}

#[lithia::test]
async fn case_cq_first_emit_moves_state() {
    let n: SourceHandle<u32> = node!(0);
    let host = node!(|n| (len) {
        let value: u32 = nonzero(*n.get())?;
        emit { len: value };
        Some(())
    });
    let ready: DerivedHandle<bool> = node!(|host.len.node.state() as state| *state.get() == State::Ready);
    lithia::flush().await;
    assert_eq!(*host.node.state().get(), State::Ready, "the body ran and left before the emit");
    assert_eq!(*host.len.node.state().get(), State::Pending);
    assert!(!*ready.get());
    n.set(42); // a synchronous rerun: the host-node's state stays `Ready`
    lithia::flush().await;
    assert_eq!(*host.len.node.state().get(), State::Ready);
    assert!(*ready.get(), "the first emit reran the reader of the output's state");
}
