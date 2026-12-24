// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AN: an async source block lives by its handles (spec §8, §10.1).

use std::time::Duration;

use lithia::{SourceHandle, node};
use lithia_test::until;
use tokio::sync::mpsc;

use crate::common::{FIRST_RUN, bump};

// A discarded one is freed before it runs, with the warning.
#[lithia::test]
async fn case_an_a_discarded_async_block_never_runs() {
    let _ = lithia_test::events(); // collect from the start
    let ran: SourceHandle<bool> = node!(false);
    let base: usize = lithia::testing::live_nodes().await;
    let line: u32 = line!() + 1;
    node!(async { ran.set(true) });
    lithia::flush().await;
    assert!(!*ran.get());
    assert_eq!(lithia::testing::live_nodes().await, base);
    assert!(lithia_test::warned(file!(), FIRST_RUN, line, Duration::from_secs(2)).await);
}

// Under a runtime lithia did not start, one aborted after its first poll warns too.
#[tokio::test]
async fn case_an_an_aborted_async_block_warns() {
    let _ = lithia_test::events(); // collect from the start
    let started: SourceHandle<bool> = node!(false);
    let line: u32 = line!() + 1;
    let block: SourceHandle<u32> = node!(async {
        started.set(true);
        std::future::pending::<u32>().await
    });
    until(|| *started.get()).await;
    drop(block);
    assert!(lithia_test::warned(file!(), FIRST_RUN, line, Duration::from_secs(2)).await);
}

// A bound async block feeding `t` keeps `t`'s watcher alive until the block's handle drops.
#[lithia::test]
async fn case_an_a_bound_feeder_keeps_the_watcher_alive() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let t: SourceHandle<u32> = node!(0);
    node!(|t| seen.set(*t.get()));
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let feeder: SourceHandle<()> = node!(async move {
        while let Some(value) = rx.recv().await {
            t.set(value);
        }
    }); // takes the only handle to `t`
    tx.send(5).unwrap();
    until(|| *seen.get() == 5).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    tx.send(6).unwrap();
    until(|| *seen.get() == 6).await;
    drop(feeder);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

// `node!(async |cfg| loop { … })` runs while `cfg` is held and restarts when it changes.
#[lithia::test]
async fn case_an_a_loop_takes_the_state_it_serves_as_a_parent() {
    let _ = lithia_test::events(); // collect from the start
    let ticks: SourceHandle<u32> = node!(0);
    let starts: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let cfg: SourceHandle<u64> = node!(1);
    let line: u32 = line!() + 1;
    node!(async |cfg| {
        starts.update(bump);
        loop {
            tokio::time::sleep(Duration::from_millis(*cfg.get())).await;
            ticks.update(bump);
        }
    });
    until(|| *ticks.get() >= 2).await; // polled a second time
    cfg.set(2);
    until(|| *starts.get() == 2 && *ticks.get() >= 4).await; // restarted on the change
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    drop(cfg);
    assert_eq!(lithia::testing::live_nodes().await, base);
    let stopped: u32 = *ticks.get();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(*ticks.get(), stopped);
    assert!(!lithia_test::warned(file!(), FIRST_RUN, line, Duration::from_millis(50)).await);
}
