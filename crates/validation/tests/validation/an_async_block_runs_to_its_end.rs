// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AN: an async source block runs to its end, whoever holds it (spec §8, §10.1).

use std::time::Duration;

use lithia::{SourceHandle, node};
use lithia_test::until;
use tokio::sync::mpsc;

use crate::common::bump;

// Nobody has to hold it.
#[lithia::test]
async fn case_an_a_discarded_async_block_runs_to_its_end() {
    let ran: SourceHandle<bool> = node!(false);
    let base: usize = lithia::testing::live_nodes().await;
    node!(async {
        tokio::task::yield_now().await;
        ran.set(true)
    });
    until(|| *ran.get()).await;
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base);
}

// An async block feeding `t` keeps `t`'s watcher alive until it ends, though its handle drops.
#[lithia::test]
async fn case_an_a_feeder_keeps_the_watcher_alive_until_it_ends() {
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
    drop(feeder);
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    tx.send(6).unwrap();
    until(|| *seen.get() == 6).await;
    drop(tx);
    while lithia::testing::live_nodes().await != base {
        tokio::task::yield_now().await;
    }
}

// `node!(async |cfg| loop { … })` restarts when `cfg` changes, and ends with its next emission once nobody holds that.
#[lithia::test]
async fn case_an_a_loop_takes_the_state_it_serves_as_a_parent() {
    let ticks: SourceHandle<u32> = node!(0);
    let starts: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let cfg: SourceHandle<u64> = node!(1);
    node!(async |cfg| {
        starts.update(bump);
        loop {
            tokio::time::sleep(Duration::from_millis(*cfg.get())).await;
            ticks.update(bump);
            emit { node: () };
        }
    });
    until(|| *ticks.get() >= 2).await;
    cfg.set(2);
    until(|| *starts.get() == 2 && *ticks.get() >= 4).await; // restarted on the change
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    drop(cfg);
    while lithia::testing::live_nodes().await != base {
        tokio::task::yield_now().await;
    }
    let stopped: u32 = *ticks.get();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(*ticks.get(), stopped);
}
