// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A source whose last handle drops while a change of it is still to come: it is culled once that is out (spec §10.1).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, Metadata, SourceHandle, StateReader, node};
use lithia_test::{Captured, events, find, until};
use tokio::sync::{Semaphore, oneshot};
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

/// `price.set(5); drop(price)`, in one batch or in a plain task, `price` scoped or not: the effect on it sees 5, then goes.
#[lithia::test]
async fn a_set_is_delivered_though_the_last_handle_dropped() {
    let base: usize = lithia::testing::live_nodes().await;
    for (in_a_batch, is_scoped) in [(true, false), (true, true), (false, false), (false, true)] {
        let price: SourceHandle<u32> = if is_scoped { node!(1).scoped() } else { node!(1) };
        let seen: Seen = seen_of(&price);
        until(|| values(&seen) == [1]).await;
        let sets_and_drops = move || {
            price.set(5);
            drop(price);
        };
        if in_a_batch {
            // A poll of a test's body is a batch.
            sets_and_drops();
        } else {
            tokio::spawn(async move { sets_and_drops() }).await.unwrap();
        }
        until(|| values(&seen) == [1, 5]).await;
        until_live(base).await;
    }
}

/// The same in a body, which writes and drops a source it doesn't name.
#[lithia::test]
async fn a_set_in_a_body_is_delivered_though_the_last_handle_dropped() {
    let base: usize = lithia::testing::live_nodes().await;
    for awaits in [false, true] {
        let price: SourceHandle<u32> = node!(1);
        let seen: Seen = seen_of(&price);
        until(|| values(&seen) == [1]).await;
        let order: Mutex<Option<SourceHandle<u32>>> = Mutex::new(Some(price));
        let starts: SourceHandle<()> = node!(());
        node!(async move |starts| {
            let price: SourceHandle<u32> = order.lock().unwrap().take().unwrap();
            price.set(5);
            drop(price);
            if *awaits {
                tokio::task::yield_now().await;
            }
        });
        until(|| values(&seen) == [1, 5]).await;
        drop(starts);
        until_live(base).await;
    }
}

/// The `5` of `price.set(5); drop(price)` arrives though the task, or the body, that wrote it panics after it (spec §6.2).
#[lithia::test]
async fn a_set_arrives_though_its_task_or_body_panics_after_it() {
    for in_body in [false, true] {
        let base: usize = lithia::testing::live_nodes().await;
        let price: SourceHandle<u32> = node!(1);
        let seen: Seen = seen_of(&price);
        until(|| values(&seen) == [1]).await;
        let only: Mutex<Option<SourceHandle<u32>>> = Mutex::new(Some(price));
        let sets_and_panics = move || {
            let price: SourceHandle<u32> = only.lock().unwrap().take().unwrap();
            price.set(5);
            drop(price);
            panic!("after a set");
        };
        if in_body {
            let starts: SourceHandle<u32> = node!(1);
            node!(move |starts| {
                let _: u32 = *starts.get();
                sets_and_panics();
            });
        } else {
            let task: tokio::task::JoinHandle<()> = tokio::spawn(lithia::task::scope(async move { sets_and_panics() }));
            assert!(task.await.is_err());
        }
        until(|| values(&seen) == [1, 5]).await;
        until_live(base).await;
    }
}

/// `x.set(5); drop(x)` reaches the reader of a scoped output though another output keeps the host-node, in a batch too.
#[lithia::test]
async fn a_scoped_output_let_go_of_with_a_change_still_reaches_its_reader() {
    for in_batch in [true, false] {
        let n: SourceHandle<u32> = node!(1);
        let host = node!((x: u32, y: u32) {});
        lithia::flush().await;
        let (x, _y): (SourceHandle<u32>, SourceHandle<u32>) = (host.x.clone().scoped(), host.y.clone());
        drop((host, n));
        let seen: Seen = seen_of(&x);
        until(|| values(&seen) == [0]).await;
        if in_batch {
            x.set(5);
            drop(x);
        } else {
            std::thread::spawn(move || (x.set(5), drop(x))).join().unwrap();
        }
        until(|| values(&seen) == [0, 5]).await;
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

/// A scoped one that is at rest, with its reader, goes at once though its last handle drops in its own load: what the load
/// gives reaches nothing.
#[lithia::test]
async fn a_scoped_source_goes_as_its_load_drops_the_last_handle() {
    let base: usize = lithia::testing::live_nodes().await;
    let user: SourceHandle<u32> = node!(1).scoped();
    let seen: Seen = seen_of(&user);
    until(|| values(&seen) == [1]).await;
    let last: SourceHandle<u32> = user.clone();
    let (dropped, is_dropped): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    user.load(async move {
        is_dropped.await.unwrap();
        drop(last);
        2
    });
    drop(user);
    lithia::flush().await;
    dropped.send(()).unwrap();
    until_live(base).await;
    assert_eq!(values(&seen), [1]);
}

/// `price.set(5); drop(price)`, `price` scoped, with a load it awaits beside: the reader sees 5, and the load goes.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_scoped_source_let_go_of_with_a_change_awaits_no_load_after_it() {
    let base: usize = lithia::testing::live_nodes().await;
    let price: SourceHandle<u32> = node!(1).scoped();
    let seen: Seen = seen_of(&price);
    until(|| values(&seen) == [1]).await;
    let (held, mut let_go): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    price.set(5);
    price.load(async move {
        let _held: oneshot::Sender<()> = held;
        std::future::pending::<u32>().await
    });
    drop(price);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(
        let_go.try_recv(),
        Err(oneshot::error::TryRecvError::Closed),
        "the load has gone, with no time of its own"
    );
    assert_eq!(values(&seen), [1, 5]);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// A scoped one let go of in the batch of a write goes on for what lives and may write it, as it does let go of later.
#[lithia::test]
async fn a_scoped_source_let_go_of_with_a_change_is_still_written_by_a_body() {
    for apart in [false, true] {
        let clock: SourceHandle<u32> = node!(1);
        let price: SourceHandle<u32> = node!(0).scoped();
        let shown: DerivedHandle<u32> = node!(|price| *price.get());
        let _writes: DerivedHandle<()> = node!(|clock| price.set(*clock.get()));
        lithia::flush().await;
        price.set(5);
        if apart {
            lithia::flush().await;
        }
        drop(price);
        lithia::flush().await;
        clock.set(7);
        until(|| *shown.get() == 7).await;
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
