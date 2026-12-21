// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CA: a source node with outputs runs its body when it is created: emitted outputs start with their values, the
//! others with `init`, and an async body leaves them pending until emitted (spec §3.7).

use std::sync::LazyLock;

use lithia::{State, node};
use tokio::sync::Notify;

/// Holds the async body of Case CA until the case has seen its outputs pending.
static GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

#[lithia::test]
async fn case_ca_a_source_body_runs_at_creation() {
    let source = node!((a { init: 0u32 }, b { init: 7u32 }, c { init: 9u32 }) {
        emit { a: 3, b: 4 };
    });
    assert_eq!((*source.a.get(), *source.b.get(), *source.c.get()), (3, 4, 9));
    assert!(source.a.node.state().get() == State::Ready);
    assert!(source.c.node.state().get() == State::Pending); // never emitted
    let later = node!((x { init: 1u32 }) async {
        GATE.notified().await;
        emit { x: 2 };
    });
    assert_eq!(*later.x.get(), 1);
    assert!(later.x.node.state().get() == State::Pending);
    GATE.notify_one();
    lithia::testing::settled(&later.x).await;
    assert_eq!(*later.x.get(), 2);
    assert!(later.x.node.state().get() == State::Ready);
}
