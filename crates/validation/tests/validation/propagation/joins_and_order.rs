// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Each node runs once per change, on settled parents, in order.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

/// Case B: diamond: the join runs once per change, never on one new parent and one old (spec §8).
#[lithia::test]
async fn case_b_diamond() {
    let a: SourceHandle<i32> = node!(1);
    let b: DerivedHandle<i32> = node!(|a| *a.get() + 1);
    let c: DerivedHandle<i32> = node!(|a| *a.get() * 10);
    let runs: SourceHandle<u32> = node!(0);
    let d: DerivedHandle<i32> = node!(|b, c| {
        runs.update(|n: &u32| n + 1);
        *b.get() + *c.get()
    });
    lithia::flush().await;
    assert_eq!((*d.get(), *runs.get()), (12, 1));

    a.set(2);
    lithia::flush().await;
    assert_eq!((*d.get(), *runs.get()), (23, 2)); // one run per change, never 3 + 10 or 2 + 20
}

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

/// Case BV: a `batches: WHOLE` join waits for every propagation window that has reached it (spec §7.2, §8).
// Two workers, so `a` is written while `slow` blocks one of them.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn case_bv_whole_batches() {
    // On partial batches, `a`'s runs the join while `b`'s is still on its way through `slow`.
    assert_eq!(reads_of_a_join(lithia::batches::PARTIAL).await, [(0, 0), (1, 0), (1, 10)]);
    // On whole batches, the join waits for `b`'s too, and runs once for both.
    assert_eq!(reads_of_a_join(lithia::batches::WHOLE).await, [(0, 0), (1, 10)]);
}

/// Case W: reflow from a node's own body reruns its children, not the node (spec §7.4).
#[lithia::test]
async fn case_w_reflow_from_its_own_body() {
    let base: usize = lithia::testing::live_nodes().await;
    let me: SourceHandle<Option<DerivedHandle<u32>>> = node!(None);
    let tick: SourceHandle<u32> = node!(0, { no_equals });
    // Counted outside lithia: a node the body wrote could not show a rerun that leaves its writes alone.
    let body_runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child_runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let node: DerivedHandle<u32> = node!(
        |tick| {
            body_runs.fetch_add(1, Ordering::SeqCst);
            if let Some(handle) = &*me.get() {
                lithia::reflow(handle);
            }
            *tick.get()
        },
        { equals: lithia::eq },
    );
    let _child: DerivedHandle<()> = node!(|node| {
        child_runs.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    me.set(Some(node.clone())); // a value cycle, broken at the end (spec §10.1)
    tick.set(0); // the same value: only the reflow can reach the child
    lithia::flush().await;
    // The node did not rerun itself, not even as a cut writer; its child did.
    assert_eq!((body_runs.load(Ordering::SeqCst), child_runs.load(Ordering::SeqCst)), (2, 2));
    me.set(None);
    lithia::flush().await;
    drop((me, tick, node, _child));
    assert_eq!(lithia::testing::live_nodes().await, base); // nothing holds itself
}
