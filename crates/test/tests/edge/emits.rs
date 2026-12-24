// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Emits as writes: what a poll releases when input waits for it, whom a release reaches after several emits, and what
//! an emit commits together (spec §3.7, §7.3 item 4, §7.6).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, node};

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

/// Writes `value` to `input` on a thread of its own and waits for it: input from outside, though a body calls it.
fn write_from_outside(input: &SourceHandle<u32>, value: u32) {
    std::thread::scope(|threads: &std::thread::Scope<'_, '_>| {
        threads.spawn(|| input.set(value));
    });
}

/// Input that arrives before every run's first emit never starves the readers or `flush`: a run that took over
/// releases what it emitted before the waiting input supersedes it (spec §7.3 item 4, Case BS).
#[lithia::test]
async fn a_host_node_whose_input_never_pauses_reaches_its_readers() {
    const BOUND: u32 = 200;
    let input: SourceHandle<u32> = node!(0);
    let feed: SourceHandle<u32> = input.clone();
    let seen: Arc<AtomicU32> = Arc::default();
    let reached: Arc<AtomicU32> = seen.clone();
    let host = node!(|input| (out: u32 { init: 0 }) {
        let value: u32 = *input.get();
        if value < BOUND && count(reached) < 3 {
            write_from_outside(feed, value + 1);
        }
        emit { out: value };
    });
    let _reader: DerivedHandle<u32> = node!(|host.out| {
        seen.fetch_add(1, Ordering::SeqCst);
        *host.out.get()
    });
    lithia::flush().await;
    lithia_test::until(|| count(&seen) >= 3 || *input.get() == BOUND).await;
    lithia::testing::settled(&host.out).await;
    assert!(*input.get() < BOUND, "the reader ran only once the input paused");
    assert_eq!(*host.out.get(), *input.get());
}

/// The same for a body that emits and suspends for good, whose runs end only as they are superseded: each run that took
/// over releases its poll first (spec §7.3 item 4, Case BS).
#[lithia::test]
async fn a_host_node_that_suspends_under_input_that_never_pauses_reaches_its_readers() {
    const BOUND: u32 = 200;
    let input: SourceHandle<u32> = node!(0);
    let feed: SourceHandle<u32> = input.clone();
    let seen: Arc<AtomicU32> = Arc::default();
    let reached: Arc<AtomicU32> = seen.clone();
    let host = node!(async |input| (out: u32 { init: 0 }) {
        let value: u32 = *input.get();
        if value < BOUND && count(reached) < 3 {
            write_from_outside(feed, value + 1);
        }
        emit { out: value };
        std::future::pending::<()>().await;
    });
    let _reader: DerivedHandle<u32> = node!(|host.out| {
        seen.fetch_add(1, Ordering::SeqCst);
        *host.out.get()
    });
    lithia::flush().await;
    lithia_test::until(|| count(&seen) >= 3 || *input.get() == BOUND).await;
    assert!(*input.get() < BOUND, "the reader ran only once the input paused");
    lithia_test::until(|| *host.out.get() == *input.get()).await;
    lithia::dispose(&host);
}

/// Input that waits for a run that took over supersedes it once the poll that emitted has released: its later emits
/// and its value land, whether the input came before its first emit or after it (spec §7.3 item 4).
#[lithia::test]
async fn a_run_that_took_over_lands_its_whole_poll_with_input_waiting() {
    for early in [true, false] {
        let input: SourceHandle<u32> = node!(0);
        let feed: SourceHandle<u32> = input.clone();
        let own: Arc<Mutex<Vec<DerivedHandle<u32>>>> = Arc::default();
        let found: Arc<Mutex<Vec<(u32, u32, u32)>>> = Arc::default();
        let (parts, starts) = (own.clone(), found.clone());
        let host = node!(|input| (first: u32 { init: 0 }, then: u32 { init: 0 }) {
            let value: u32 = *input.get();
            if let [first, then] = parts.lock().unwrap().as_slice() {
                starts.lock().unwrap().push((value, *first.get(), *then.get()));
            }
            // The run at 1 is superseded; the one at 2 takes over from it, and finds 3 waiting.
            if value == 1 || (value == 2 && *early) {
                write_from_outside(feed, value + 1);
            }
            emit { first: value };
            if value == 2 && !*early {
                write_from_outside(feed, value + 1);
            }
            emit { then: value };
            value
        });
        lithia::flush().await;
        *own.lock().unwrap() = vec![host.first.clone(), host.then.clone()];
        input.set(1);
        lithia_test::until(|| *input.get() == 3).await;
        lithia::testing::settled(&host.first).await;
        assert_eq!(*found.lock().unwrap(), vec![(1, 0, 0), (2, 0, 0), (3, 2, 2)], "early: {early}");
        assert_eq!((*host.first.get(), *host.then.get(), *host.node.get()), (3, 3, 3));
        own.lock().unwrap().clear();
    }
}
