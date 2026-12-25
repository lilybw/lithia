// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BS: an async node whose input outpaces its body still publishes, and one with outputs still reaches their
//! readers (spec §7.3, §8).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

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
    let host = node!(async |input| (out: u32 { init: 0 }) {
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
