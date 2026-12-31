// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a handle does: modify, reflow, streams, state and error.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{Changes, DerivedHandle, Failure, Ref, SourceHandle, State, StateReader, node};

/// Case V: reflow reruns children on an equal value (spec §3.5).
#[lithia::test]
async fn case_v_reflow() {
    let a: SourceHandle<i32> = node!(1, { equals: lithia::eq });
    let runs: SourceHandle<u32> = node!(0);
    let _child: DerivedHandle<()> = node!(|a| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    a.set(1); // equal, so nothing propagates
    lithia::flush().await;
    assert_eq!(*runs.get(), 1);
    lithia::reflow(&a); // raises the version: the child reruns on the same value
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}

/// Case Y: `changes()` yields the current value first and ends at disposal (spec §3.6).
#[lithia::test]
async fn case_y_changes() {
    let n: SourceHandle<u32> = node!(1);
    let mut stream: Changes<u32> = n.changes();
    assert_eq!(*stream.next().await.unwrap(), 1); // the current value first
    n.set(2);
    assert_eq!(*stream.next().await.unwrap(), 2);
    lithia::dispose(&n);
    assert!(stream.next().await.is_none()); // the stream ends with the node (spec §10.5)
}

/// Case Z: `modify` publishes a changed copy (spec §6.1).
#[lithia::test]
async fn case_z_modify() {
    let history: SourceHandle<Vec<u32>> = node!(Vec::new(), { equals: lithia::eq });
    let runs: SourceHandle<u32> = node!(0);
    let _watch: DerivedHandle<()> = node!(|history| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    let before: Ref<Vec<u32>> = history.get();
    history.modify(|v: &mut Vec<u32>| v.push(1));
    lithia::flush().await;
    assert_eq!(*history.get(), vec![1]);
    assert!(before.is_empty()); // a reader's old value never changes under it (spec §6.1)
    assert_eq!(*runs.get(), 2);
    history.modify(|_v: &mut Vec<u32>| {}); // an equal result propagates nothing (spec §6.4)
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}

/// Case CL: a node's state and error are read, depended on and streamed apart: a reader of either reruns only when
/// it changes, a reader of the value for neither, and the error is kept while a rerun is pending (spec §3.4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn case_cl_state_and_error() {
    let n: SourceHandle<u32> = node!(4);
    let gate: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let quotient: DerivedHandle<u32> = node!(async |n| {
        let input: u32 = *n.get();
        assert!(input != 0, "divided by zero");
        if input == 5 {
            gate.notified().await;
        }
        100 / input
    });
    let (states, errors, values): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let state: DerivedHandle<State> = node!(|quotient.node.state() as state| {
        states.fetch_add(1, Ordering::SeqCst);
        *state.get()
    }, { init: State::Pending });
    let failed: DerivedHandle<bool> = node!(|quotient.node.error()| {
        errors.fetch_add(1, Ordering::SeqCst);
        quotient.node.error().get().is_some()
    });
    let value: DerivedHandle<u32> = node!(|quotient| {
        values.fetch_add(1, Ordering::SeqCst);
        *quotient.get()
    });
    let mut stream: StateReader = quotient.node.state();
    let runs = || -> [u32; 3] { [&states, &errors, &values].map(|runs: &Arc<AtomicU32>| runs.load(Ordering::SeqCst)) };
    // Each has run: `failed` shows what it starts with until then, which is what its first run gives.
    lithia_test::until(|| *state.get() == State::Ready && *value.get() == 25 && runs()[1] == 1).await;
    let base: [u32; 3] = runs();

    n.set(0); // fails: the state and the error change, the value does not
    lithia_test::until(|| *state.get() == State::Failed && *failed.get()).await;
    let message: Option<String> =
        (*quotient.node.error().get()).as_ref().map(|failure: &Arc<Failure>| failure.message.clone());
    assert_eq!(message.as_deref(), Some("divided by zero"));
    assert_eq!(runs(), [base[0] + 1, base[1] + 1, base[2]]);

    n.set(5); // the rerun suspends: pending, with the failure kept until it ends
    lithia_test::until(|| *state.get() == State::Pending).await;
    assert!(*failed.get(), "the error is kept while the rerun is pending");
    assert_eq!(runs(), [base[0] + 2, base[1] + 1, base[2]]);
    gate.notify_one();
    lithia_test::until(|| *state.get() == State::Ready && !*failed.get() && *value.get() == 20).await;
    assert_eq!(runs(), [base[0] + 3, base[1] + 2, base[2] + 1], "its success cleared the error");

    // A reader is a stream of what it reads: the newest state, as it fell behind.
    assert_eq!(stream.next().await.as_deref(), Some(&State::Ready));
}
