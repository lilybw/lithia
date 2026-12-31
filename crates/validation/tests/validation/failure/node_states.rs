// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The states a failing node passes through.

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, State, node};

/// Case CP: a run its runtime drops while it waits ends as a failure, `Pending` then `Failed`, and never `Ready`
/// first, to a reader on another runtime (spec §7.3, §9.2).
#[test]
fn case_cp_runtime_shutdown_fails_its_runs() {
    let rt_a: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let rt_b: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let input: SourceHandle<u32> = rt_a.block_on(async { node!(1) });
    // Waits for good, on the runtime that goes.
    let waiting: DerivedHandle<u32> = rt_a.block_on(async {
        node!(async |input| {
            std::future::pending::<()>().await;
            *input.get()
        })
    });
    let seen: Arc<Mutex<Vec<State>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder: DerivedHandle<()> = rt_b.block_on(async {
        let seen: Arc<Mutex<Vec<State>>> = seen.clone();
        let recorder: DerivedHandle<()> = node!(|waiting.node.state() as state| {
            seen.lock().unwrap().push(*state.get());
        });
        lithia::flush().await;
        recorder
    });
    assert_eq!(*seen.lock().unwrap(), [State::Pending]);
    drop(rt_a);
    rt_b.block_on(lithia::flush());
    assert_eq!(*seen.lock().unwrap(), [State::Pending, State::Failed], "the shutdown never showed it ready");
    assert_eq!(waiting.node.state().get(), State::Failed);
    drop((input, waiting, recorder));
}
