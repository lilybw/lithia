// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BV: a `batches: WHOLE` join waits for every propagation window that has reached it (spec §7.2, §8).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

async fn reads_of_a_join(batches: lithia::batches::Batches) -> Vec<(u32, u32)> {
    let a: SourceHandle<u32> = node!(0);
    let b: SourceHandle<u32> = node!(0);
    // `slow` holds `b`'s propagation window at the gate until `a`'s window has reached the join.
    let (open, gate): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let gate: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(gate));
    let slow: DerivedHandle<u32> = node!(|b| {
        let value: u32 = *b.get();
        if value > 0 {
            // Blocking hands the worker's queue on, or a run tokio queued behind this one waits too.
            tokio::task::block_in_place(|| {
                let _ = gate.lock().unwrap().recv();
            });
        }
        value * 10
    });
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::new(Mutex::new(Vec::new()));
    let _join: DerivedHandle<()> = node!(
        |a, slow| {
            let pair: (u32, u32) = (*a.get(), *slow.get());
            seen.lock().unwrap().push(pair);
        },
        { batches: batches },
    );
    lithia::flush().await;
    b.set(1);
    tokio::task::yield_now().await; // delivers `b`'s propagation window, which frames the join and waits in `slow`
    a.set(1);
    tokio::task::yield_now().await;
    if batches == lithia::batches::PARTIAL {
        // `a`'s propagation window runs the join while `b`'s is still held. Bounded below the harness timeout, so
        // a stall says which step it was, and that timers still ran.
        let deadline: tokio::time::Instant = tokio::time::Instant::now() + Duration::from_secs(10);
        while seen.lock().unwrap().len() < 2 {
            assert!(tokio::time::Instant::now() < deadline, "the join never ran on `a`'s propagation window: {seen:?}");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    open.send(()).unwrap();
    let settled: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(10), lithia::flush()).await;
    assert!(settled.is_ok(), "`b`'s propagation window never settled once `slow` was let go: {seen:?}");
    let reads: Vec<(u32, u32)> = seen.lock().unwrap().clone();
    reads
}

// Two workers, so `a` is written while `slow` blocks one of them.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn case_bv_whole_batches() {
    // On partial batches, `a`'s runs the join while `b`'s is still on its way through `slow`.
    assert_eq!(reads_of_a_join(lithia::batches::PARTIAL).await, [(0, 0), (1, 0), (1, 10)]);
    // On whole batches, the join waits for `b`'s too, and runs once for both.
    assert_eq!(reads_of_a_join(lithia::batches::WHOLE).await, [(0, 0), (1, 10)]);
}
