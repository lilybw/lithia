// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CG: an output is pending with `init`, or its type's default, until its first value, whatever its body does; then
//! no run changes its state but by an emit, and a panic fails those whose `resilience` says so (spec §3.7 rule 5).

use std::sync::LazyLock;

use lithia::{SourceHandle, State, node};
use tokio::sync::Notify;

/// Holds an async body of the case until it has seen its outputs pending.
static GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

#[lithia::test]
async fn case_cg_an_output_is_pending_until_first_emitted() {
    let n: SourceHandle<u32> = node!(0);
    let g = node!(|n| (always, sometimes { init: 7u32 }, defaulted { resilience: NONE }) {
        let v: u32 = *n.get();
        // Before the emits: they are writes, which land before a panic that comes after them (Case AE).
        assert!(v != 5, "five");
        emit { always: v };
        if v > 1 {
            emit { sometimes: v, defaulted: v };
        }
    });
    let states = || {
        [g.always.node.state(), g.sometimes.node.state(), g.defaulted.node.state()]
            .map(|state: lithia::StateReader| *state.get())
    };
    lithia::flush().await;
    assert_eq!(states(), [State::Ready, State::Pending, State::Pending], "a body that ends gives no value");
    assert_eq!((*g.always.get(), *g.sometimes.get(), *g.defaulted.get()), (0, 7, 0));
    n.set(5); // the body panics: `defaulted` fails with it, and the others are as they were
    lithia::flush().await;
    assert_eq!(states(), [State::Ready, State::Pending, State::Failed]);
    n.set(1); // recovered: `defaulted` still waits for its first value
    lithia::flush().await;
    assert_eq!(states(), [State::Ready, State::Pending, State::Pending]);
    n.set(7); // `sometimes` is emitted its init: equal, and a success all the same
    lithia::flush().await;
    assert_eq!(states(), [State::Ready; 3]);
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (7, 7));

    let waits = node!(|n| (first, second { init: 9u32 }, never { init: 1u32 }) {
        emit { first: *n.get() };
        GATE.notified().await;
        emit { second: *n.get() };
    });
    let states = || {
        [waits.first.node.state(), waits.second.node.state(), waits.never.node.state()]
            .map(|state: lithia::StateReader| *state.get())
    };
    for (value, second) in [(7, State::Pending), (8, State::Ready)] {
        n.set(value);
        lithia::flush().await;
        assert_eq!((states(), *waits.first.get()), ([State::Ready, second, State::Pending], value));
        GATE.notify_one();
        lithia::testing::settled(&waits).await;
        assert_eq!(
            (states(), *waits.second.get(), *waits.never.get()),
            ([State::Ready, State::Ready, State::Pending], value, 1)
        );
    }
}
