// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BY: a function named by `node!` is called and an async one awaited, a future value is awaited, and a value in
//! parentheses or of a generic type is kept (spec §3.1).

use std::sync::LazyLock;

use lithia::{NodeValue, SourceHandle, State, node};
use tokio::sync::Notify;

/// Holds `loaded` until the case has seen its node pending.
static GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

fn answer() -> u32 {
    42
}

async fn loaded() -> String {
    GATE.notified().await;
    "loaded".to_string()
}

async fn doubled(n: u32) -> u32 {
    n * 2
}

/// A source node in generic code, where the value's type says nothing of functions or futures.
fn kept<T: NodeValue + PartialEq>(value: T) -> SourceHandle<T> {
    node!(value)
}

#[lithia::test]
async fn case_by_functions_and_futures_make_sources() {
    let called: SourceHandle<u32> = node!(answer);
    assert_eq!(*called.get(), 42);

    let user: SourceHandle<String> = node!(loaded, { init: "guest".to_string() });
    assert!(user.node.state().get() == State::Pending);
    assert_eq!(user.get().as_str(), "guest"); // the initial value while pending
    GATE.notify_one();
    lithia::testing::settled(&user).await;
    assert_eq!(user.get().as_str(), "loaded");

    let awaited: SourceHandle<u32> = node!(doubled(7));
    lithia::testing::settled(&awaited).await;
    assert_eq!(*awaited.get(), 14);

    let stored: SourceHandle<fn() -> u32> = node!((answer));
    assert_eq!((*stored.get())(), 42);

    let generic: SourceHandle<u32> = kept(5);
    assert_eq!(*generic.get(), 5);
}
