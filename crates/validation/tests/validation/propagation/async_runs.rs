// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runs that wait: pending, superseded, protected.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, State, node};
use tokio::sync::oneshot;

/// Case D: optimistic async: a child runs on the prior value, then on the async result (spec §8).
#[lithia::test]
async fn case_d_optimistic_async() {
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let gate: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(Some(rx)));
    let id: SourceHandle<u32> = node!(7);
    let name: DerivedHandle<String> = node!(async |id| {
        let rx: Option<oneshot::Receiver<()>> = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            rx.await.ok();
        }
        format!("user-{}", id.get())
    });
    let seen: SourceHandle<Vec<String>> = node!(Vec::new());
    let _view: DerivedHandle<()> = node!(|name| {
        let current: String = (*name.get()).clone();
        seen.update(|old: &Vec<String>| {
            let mut v: Vec<String> = old.clone();
            v.push(current);
            v
        });
    });
    lithia::flush().await; // `name` waits on the gate; `_view` ran on the prior value
    tx.send(()).unwrap(); // only now let the fetch finish
    lithia::testing::settled(&name).await; // the async result, and the rerun it caused
    assert_eq!(*seen.get(), vec![String::new(), "user-7".to_string()]); // prior value, then the async result
}

/// Case G: async source node: `init` while pending, and a write that supersedes the block (spec §8).
#[lithia::test]
async fn case_g_async_source() {
    let user: SourceHandle<String> = node!(
        async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            "loaded".to_string()
        },
        { init: "guest".to_string() },
    );
    assert!(user.node.state().get() == State::Pending);
    assert_eq!(user.get().as_str(), "guest"); // initial value while pending
    lithia::testing::settled(&user).await;
    assert_eq!(user.get().as_str(), "loaded");

    let slow: SourceHandle<u32> = node!(async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        1
    });
    slow.set(2); // supersedes the pending block, which is aborted
    lithia::testing::settled(&slow).await;
    assert_eq!(*slow.get(), 2);
}

/// Case AA: `spawn_blocking` from a body (spec §7.4).
#[lithia::test]
async fn case_aa_spawn_blocking_from_a_body() {
    let input: SourceHandle<u32> = node!(3);
    let result: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let work: DerivedHandle<()> = node!(async |input, result| {
        runs.update(|n: &u32| n + 1);
        let (n, out): (u32, SourceHandle<u32>) = (*input.get(), result.clone());
        lithia::spawn_blocking(move || out.set(n * n)).await.unwrap(); // one of this run's deliveries (spec §7.1)
    });
    lithia::testing::settled(&work).await;
    assert_eq!((*result.get(), *runs.get()), (9, 1)); // the write-back is attributed, so `work` is cut
}

/// Case BS: an async node whose input outpaces its body still publishes, and one with outputs still reaches their
/// readers (spec §7.3, §8).
#[lithia::test]
async fn case_bs_progress_under_fast_input() {
    let input: SourceHandle<u32> = node!(0);
    let slow: DerivedHandle<u32> = node!(async |input| {
        let value: u32 = *input.get();
        tokio::time::sleep(Duration::from_millis(8)).await;
        value
    });
    let mut published: Vec<u32> = Vec::new();
    for value in 1..=40u32 {
        input.set(value);
        lithia::flush().await;
        tokio::time::sleep(Duration::from_millis(2)).await;
        published.push(*slow.get());
    }
    published.dedup();
    assert!(published.len() > 2, "{published:?}"); // a replacement run finishes before it is replaced
    lithia::testing::settled(&slow).await;
    assert_eq!(*slow.get(), 40);
}

#[lithia::test]
async fn case_bs_an_output_reaches_its_readers_under_input_that_never_pauses() {
    const BOUND: u32 = 200;
    let input: SourceHandle<u32> = node!(0);
    let feed: SourceHandle<u32> = input.clone();
    let runs: Arc<AtomicU32> = Arc::default();
    let reached: Arc<AtomicU32> = runs.clone();
    let host = node!(async |input| (out: u32) {
        let value: u32 = *input.get();
        // The next input comes from outside while every run is still before its first emit.
        if value < BOUND && reached.load(Ordering::SeqCst) < 3 {
            std::thread::scope(|threads: &std::thread::Scope<'_, '_>| {
                threads.spawn(|| feed.set(value + 1));
            });
        }
        emit { out: value };
        tokio::task::yield_now().await;
    });
    let reader: DerivedHandle<u32> = node!(|host.out| {
        runs.fetch_add(1, Ordering::SeqCst);
        *host.out.get()
    });
    lithia::flush().await;
    lithia::testing::settled(&input).await;
    assert!(*input.get() < BOUND, "the reader ran only once the input paused");
    assert_eq!((*host.out.get(), *reader.get()), (*input.get(), *input.get()));
}
