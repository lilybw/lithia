// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CQ: an output's first emit moves its state from `Pending` to `Ready`, whatever its host-node's state, so a
//! reader of the output's state reruns then (spec §3.4, §3.7 rule 5).

use std::sync::LazyLock;

use lithia::{DerivedHandle, SourceHandle, State, node};
use tokio::sync::Notify;

/// Holds the body until the case has seen its output pending beside a `Ready` host-node.
static GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

#[lithia::test]
async fn case_cq_first_emit_moves_state() {
    let n: SourceHandle<u32> = node!(42);
    let host = node!(|n| (len) {
        emit { node: true };
        GATE.notified().await;
        emit { len: *n.get() };
    });
    let ready: DerivedHandle<bool> = node!(|host.len.node.state() as state| *state.get() == State::Ready);
    lithia::flush().await;
    assert_eq!(*host.node.state().get(), State::Ready, "the body gave the host-node its value");
    assert_eq!(*host.len.node.state().get(), State::Pending);
    assert!(!*ready.get());
    GATE.notify_one();
    lithia::testing::settled(&host).await;
    assert_eq!((*host.len.get(), *host.len.node.state().get()), (42, State::Ready));
    assert!(*ready.get(), "the first emit reran the reader of the output's state");
}
