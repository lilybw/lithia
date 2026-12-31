// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What may be written as a node's value and options.

use std::sync::LazyLock;

use lithia::{DerivedHandle, NodeValue, SourceHandle, State, node};
use tokio::sync::Notify;

/// Case BM: an option's value may be any expression of its type (spec §3.2).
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

/// Case BY: a function named by `node!` is called and an async one awaited, a future value is awaited, and a value in
/// parentheses or of a generic type is kept (spec §3.1).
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

/// Case CE: a node given as the value of `node!` is that node; in parentheses it is held as a value (spec §3.1).
#[lithia::test]
async fn case_ce_a_node_given_as_the_value_is_that_node() {
    let a: SourceHandle<u32> = node!(1);
    let same: SourceHandle<u32> = node!(a.clone());
    same.set(5);
    assert_eq!(*a.get(), 5);
    let held: SourceHandle<SourceHandle<u32>> = node!((a.clone()));
    assert_eq!(*held.get().get(), 5);
    let d: DerivedHandle<u32> = node!(|a| *a.get() + 1);
    let also: DerivedHandle<u32> = node!(d.clone());
    a.set(7);
    lithia::flush().await;
    assert_eq!((*d.get(), *also.get()), (8, 8));
}
