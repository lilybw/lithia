// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A source whose last handle drops while a change of it is still to come: it is culled once that is out (spec §10.1).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{Metadata, SourceHandle, StateReader, node};
use lithia_test::{Captured, events, find, until};
use tokio::sync::Semaphore;
use tokio::time::sleep;
use tracing::Level;

/// The values an effect has seen.
type Seen = Arc<Mutex<Vec<u32>>>;

/// An effect on `source` that notes each value.
fn seen_of(source: &SourceHandle<u32>) -> Seen {
    let seen: Seen = Arc::default();
    let sees: Seen = seen.clone();
    let source: SourceHandle<u32> = source.clone();
    node!(|source| sees.lock().unwrap().push(*source.get()));
    seen
}

fn values(seen: &Seen) -> Vec<u32> {
    seen.lock().unwrap().clone()
}

/// Waits until `nodes` nodes are left.
async fn until_live(nodes: usize) {
    while lithia::testing::live_nodes().await != nodes {
        tokio::task::yield_now().await;
    }
}

/// `user.load(fetch()); drop(user)`: the load lands, once, and its reader goes with it.
#[lithia::test]
async fn a_load_lands_though_the_last_handle_dropped() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let opens: Arc<Semaphore> = gate.clone();
    let user: SourceHandle<u32> = node!(1);
    let seen: Seen = seen_of(&user);
    until(|| values(&seen) == [1]).await;
    user.load(async move {
        opens.acquire().await.unwrap().forget();
        2
    });
    drop(user);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "it awaits its load");
    gate.add_permits(1);
    until(|| values(&seen) == [1, 2]).await;
    until_live(base).await;
}

/// A load has ten seconds from the drop on: one of nine lands, one of eleven is stopped, with a warning.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_load_has_ten_seconds_once_its_source_is_dropped() {
    let _ = events();
    let base: usize = lithia::testing::live_nodes().await;
    for (takes, sees, line) in [(9, vec![1, 2], line!() + 1), (11, vec![1], line!() + 1)] {
        let user: SourceHandle<u32> = node!(1);
        let seen: Seen = seen_of(&user);
        lithia::flush().await;
        user.load(async move {
            sleep(Duration::from_secs(takes)).await;
            2
        });
        drop(user);
        sleep(Duration::from_secs(12)).await;
        assert_eq!(values(&seen), sees, "a load of {takes} seconds");
        assert_eq!(lithia::testing::live_nodes().await, base, "a load of {takes} seconds");
        let site: String = format!("dropped_sources.rs:{line}");
        let warned: Option<Captured> =
            find(Level::WARN, &["stopped after ten seconds", &site], Duration::from_millis(100)).await;
        assert_eq!(warned.is_some(), takes == 11, "a load of {takes} seconds");
    }
}

/// A clock that nobody holds ticks on, and is culled as its block ends.
#[lithia::test]
async fn an_async_source_that_nobody_holds_runs_until_its_block_ends() {
    let base: usize = lithia::testing::live_nodes().await;
    let ticks: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let ticked: Arc<AtomicUsize> = Arc::default();
    let (permits, counts): (Arc<Semaphore>, Arc<AtomicUsize>) = (ticks.clone(), ticked.clone());
    drop(node!(async {
        for n in 1..=3u32 {
            permits.acquire().await.unwrap().forget();
            counts.fetch_add(1, Ordering::SeqCst);
            emit { node: n };
            tokio::task::yield_now().await;
        }
    }));
    for n in 1..=2 {
        ticks.add_permits(1);
        until(|| ticked.load(Ordering::SeqCst) == n).await;
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, base + 1, "it ticks on");
    }
    ticks.add_permits(1);
    until(|| ticked.load(Ordering::SeqCst) == 3).await;
    until_live(base).await;
}

/// A write ends the block, started or not, and with it what held the source.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn an_async_source_whose_block_a_write_replaced_goes_with_its_last_handle() {
    let base: usize = lithia::testing::live_nodes().await;
    for started in [false, true] {
        let clock: SourceHandle<u32> = node!(async { std::future::pending::<u32>().await });
        if started {
            lithia::flush().await;
            tokio::task::yield_now().await;
        }
        clock.set(7);
        drop(clock);
        until_live(base).await;
    }
}

/// A scoped one is stopped as its last handle drops: `scoped` ends what the handle leaves.
#[lithia::test]
async fn a_scoped_async_source_stops_with_its_last_handle() {
    let base: usize = lithia::testing::live_nodes().await;
    let clock: SourceHandle<u32> = node!(async { std::future::pending::<u32>().await }).scoped();
    let state: StateReader = clock.state();
    lithia::flush().await;
    drop((clock, state));
    until_live(base).await;
}
