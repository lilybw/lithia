// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node that is to be culled while it is at work has ten seconds for its next emission (spec §1, §10.1).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, StateReader, node};
use lithia_test::{Captured, events, find};
use tokio::time::{Instant, sleep};
use tracing::Level;

/// Notes how many seconds after `since` its body was dropped.
struct NotesWhenItEnds {
    since: Instant,
    seconds: Arc<AtomicUsize>,
}

impl Drop for NotesWhenItEnds {
    fn drop(&mut self) {
        self.seconds.store(self.since.elapsed().as_secs() as usize, Ordering::SeqCst);
    }
}

/// A run that takes nine seconds more ends, one that takes eleven is stopped after ten, with a warning.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_run_has_ten_seconds_once_nothing_can_change_its_node() {
    let _ = events();
    let base: usize = lithia::testing::live_nodes().await;
    for (takes, runs_to_its_end, stopped_after) in [(9, 1, 9), (11, 0, 10)] {
        let (seconds, ran): (Arc<AtomicUsize>, Arc<AtomicUsize>) = Default::default();
        let (notes, runs): (Arc<AtomicUsize>, Arc<AtomicUsize>) = (seconds.clone(), ran.clone());
        let since: Instant = Instant::now();
        let n: SourceHandle<u32> = node!(1);
        let line: String = format!("time_for_last_emission.rs:{}", line!() + 1);
        node!(async |n| {
            let _ends: NotesWhenItEnds = NotesWhenItEnds { since: *since, seconds: notes.clone() };
            let _: u32 = *n.get();
            sleep(Duration::from_secs(*takes)).await;
            runs.fetch_add(1, Ordering::SeqCst);
        });
        lithia::flush().await;
        drop(n);
        sleep(Duration::from_secs(12)).await;
        assert_eq!(ran.load(Ordering::SeqCst), runs_to_its_end, "a run of {takes} seconds");
        assert_eq!(seconds.load(Ordering::SeqCst), stopped_after, "a run of {takes} seconds");
        assert_eq!(lithia::testing::live_nodes().await, base, "a run of {takes} seconds");
        let warned: Option<Captured> =
            find(Level::WARN, &["stopped after ten seconds", &line], Duration::from_millis(100)).await;
        assert_eq!(warned.is_some(), runs_to_its_end == 0, "a run of {takes} seconds");
    }
}

/// The time begins as the node loses its last potential, however long its run has gone on; a reader that comes back ends it,
/// and it begins anew as that goes.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn the_ten_seconds_begin_as_the_node_can_change_no_more() {
    let base: usize = lithia::testing::live_nodes().await;
    let seconds: Arc<AtomicUsize> = Arc::default();
    let notes: Arc<AtomicUsize> = seconds.clone();
    let since: Instant = Instant::now();
    let n: SourceHandle<u32> = node!(1);
    let waits: DerivedHandle<u32> = node!(async |n| {
        let _ends: NotesWhenItEnds = NotesWhenItEnds { since: *since, seconds: notes.clone() };
        let value: u32 = *n.get();
        std::future::pending::<()>().await;
        value
    });
    // Holds nothing until it is cloned.
    let state: StateReader = waits.node.state();
    lithia::flush().await;
    sleep(Duration::from_secs(60)).await;
    drop((n, waits));
    sleep(Duration::from_secs(5)).await;
    let kept: StateReader = state.clone();
    sleep(Duration::from_secs(100)).await;
    assert_eq!(seconds.load(Ordering::SeqCst), 0, "a reader holds it");
    drop((kept, state));
    sleep(Duration::from_secs(9)).await;
    assert_eq!(seconds.load(Ordering::SeqCst), 0, "it has ten seconds again");
    sleep(Duration::from_secs(2)).await;
    assert_eq!(seconds.load(Ordering::SeqCst), 175);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// What has reached a node only since it is to be culled may supersede its run, but never puts off its end: it ends with
/// the next emission, however fast its other parent changes.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_parent_that_changes_faster_than_a_node_runs_does_not_put_off_its_end() {
    let base: usize = lithia::testing::live_nodes().await;
    let started: Arc<AtomicUsize> = Arc::default();
    let starts: Arc<AtomicUsize> = started.clone();
    let price: SourceHandle<u32> = node!(1).scoped();
    let rates: SourceHandle<u32> = node!(0);
    let total: DerivedHandle<u32> = node!(async |price, rates| {
        let total: u32 = *price.get() * *rates.get();
        starts.fetch_add(1, Ordering::SeqCst);
        sleep(Duration::from_millis(100)).await;
        total
    });
    drop(total);
    for rate in 1..=1000u32 {
        rates.set(rate);
        sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    let before: usize = started.load(Ordering::SeqCst);
    let dropped: Instant = Instant::now();
    drop(price);
    while lithia::testing::live_nodes().await != base + 1 {
        rates.update(|rate: &u32| rate + 1);
        sleep(Duration::from_millis(1)).await;
    }
    let runs: usize = started.load(Ordering::SeqCst) - before;
    assert!(runs <= 2, "{runs} runs started since");
    assert!(dropped.elapsed() < Duration::from_millis(300), "it took {:?}", dropped.elapsed());
}

/// The ten seconds are the node's: a run that supersedes the one before, which nothing protects once it has emitted to
/// `shown`, gets none of its own.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_run_that_supersedes_another_keeps_to_the_same_ten_seconds() {
    let base: usize = lithia::testing::live_nodes().await;
    let started: Arc<AtomicUsize> = Arc::default();
    let starts: Arc<AtomicUsize> = started.clone();
    let price: SourceHandle<u32> = node!(1).scoped();
    let rates: SourceHandle<u32> = node!(0);
    node!(async |price, rates| (shown: u32) {
        starts.fetch_add(1, Ordering::SeqCst);
        emit { shown: *price.get() * *rates.get() };
        sleep(Duration::from_secs(3)).await;
    });
    sleep(Duration::from_secs(1)).await;
    let before: usize = started.load(Ordering::SeqCst);
    let dropped: Instant = Instant::now();
    drop(price);
    while lithia::testing::live_nodes().await != base + 1 {
        rates.update(|rate: &u32| rate + 1);
        sleep(Duration::from_secs(1)).await;
    }
    assert!(started.load(Ordering::SeqCst) - before > 5, "each change supersedes the run");
    assert_eq!(dropped.elapsed().as_secs(), 10);
}

/// The nodes of a cycle hold each other, so none is to be culled, and no time limit ends the run at work.
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_cycle_at_work_goes_on_without_a_limit() {
    let base: usize = lithia::testing::live_nodes().await;
    let ended: Arc<AtomicBool> = Arc::default();
    let ends: Arc<AtomicBool> = ended.clone();
    let turn: SourceHandle<u32> = node!(1);
    node!(async |turn| {
        let this: u32 = *turn.get();
        sleep(Duration::from_secs(60)).await;
        turn.set(this);
        ends.store(true, Ordering::SeqCst);
    });
    lithia::flush().await;
    drop(turn);
    sleep(Duration::from_secs(61)).await;
    assert!(ended.load(Ordering::SeqCst));
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}
