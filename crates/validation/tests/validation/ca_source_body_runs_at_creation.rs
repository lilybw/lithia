// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CA: a source node with outputs runs its body when it is created: emitted outputs start with their values, the
//! others with `init`, all of them `Ready`, and an async body leaves them pending until emitted; a block without outputs gives its node what
//! it emits, as its body does (spec §3.1, §3.7).

use std::sync::LazyLock;

use lithia::{SourceHandle, State, node};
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
    assert!(source.c.node.state().get() == State::Ready); // never emitted, and the body has ended
    let both = node!((a) { emit { node: 5u32, a: 6u32 } });
    let alone: SourceHandle<u32> = node!({ emit { node: 5 } });
    let filtered: SourceHandle<u32> = node!({
        if *both.a.get() > 9 {
            emit { node: 1 }
        }
    });
    let returned: SourceHandle<u32> = node!({
        emit { node: 1 };
        2
    });
    assert_eq!([*alone.get(), *both.node.get(), *filtered.get(), *returned.get()], [5, 5, 0, 2]);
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
