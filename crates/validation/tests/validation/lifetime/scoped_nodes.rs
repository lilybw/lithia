// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes with .scoped().

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, State, node};
use lithia_test::until;

use crate::common::bump;

const UNREAD: &str = "nothing reads it";

/// A per-request memo that drops its handle; returns the line it is created on.
fn per_request(rates: &SourceHandle<f64>, hits: &Arc<AtomicU32>) -> u32 {
    let rates: SourceHandle<f64> = rates.clone();
    let hits: Arc<AtomicU32> = hits.clone();
    let line: u32 = line!() + 1;
    let price: DerivedHandle<f64> = node!(|rates| {
        hits.fetch_add(1, Ordering::SeqCst);
        *rates.get() * 2.0
    });
    let _ = price.get();
    line
}

async fn handler(rates: &SourceHandle<f64>, metrics: &SourceHandle<u32>, hang: bool) -> f64 {
    let (rates, metrics): (SourceHandle<f64>, SourceHandle<u32>) = (rates.clone(), metrics.clone());
    let input: SourceHandle<f64> = node!(3.0);
    let price: DerivedHandle<f64> = node!(|input, rates| *input.get() * *rates.get()).scoped();
    node!(|price, rates| {
        let _ = (*price.get(), *rates.get());
        metrics.update(bump);
    }); // hangs off `price`, with a second, long-lived parent
    lithia::flush().await;
    if hang {
        std::future::pending::<()>().await;
    }
    *price.get()
}

/// Case AT: per-request memos (spec §10.1, §12).
#[lithia::test]
async fn case_at_per_request_memos() {
    let _ = lithia_test::events(); // collect from the start
    let metrics: SourceHandle<u32> = node!(0);
    let hits: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let base: usize = lithia::testing::live_nodes().await;
    let rates: SourceHandle<f64> = node!(1.5);
    let line: u32 = per_request(&rates, &hits);
    lithia::flush().await;
    assert!(lithia_test::warned(file!(), UNREAD, line, Duration::from_secs(2)).await);
    rates.set(2.0);
    lithia::flush().await;
    assert_eq!((hits.load(Ordering::SeqCst), lithia::testing::live_nodes().await), (2, base + 2)); // still running
    lithia::dispose(&rates);
    assert_eq!(lithia::testing::live_nodes().await, base); // freed with the state it ran on

    // A memo that also writes, in Case T's shape, does not warn.
    let x: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let line: u32 = line!() + 1;
    node!(|doubled| {
        let over: bool = *doubled.get() > 20;
        if over {
            x.set(10);
        }
        over
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!(*x.get(), 10);
    assert!(!lithia_test::warned(file!(), UNREAD, line, Duration::from_millis(50)).await);
    drop((x, doubled));

    // Scoped, the memo and what hangs off it go with the handler.
    let rates: SourceHandle<f64> = node!(2.0);
    let base: usize = lithia::testing::live_nodes().await;
    assert_eq!(handler(&rates, &metrics, false).await, 6.0);
    assert_eq!((*metrics.get(), lithia::testing::live_nodes().await), (1, base));
    rates.set(3.0);
    lithia::flush().await;
    assert_eq!(*metrics.get(), 1);
    let (r, m): (SourceHandle<f64>, SourceHandle<u32>) = (rates.clone(), metrics.clone());
    let task: tokio::task::JoinHandle<f64> = tokio::spawn(async move { handler(&r, &m, true).await });
    until(|| *metrics.get() >= 2).await; // outside a lithia task, the child may run twice
    task.abort();
    assert!(task.await.is_err());
    lithia::testing::settled(&rates).await; // `flush` waits for no run of that task's scope (spec §11.3)
    let before: u32 = *metrics.get();
    rates.set(4.0);
    lithia::flush().await;
    assert_eq!(*metrics.get(), before); // also freed when the future is cancelled
}

type Slot = Arc<Mutex<Option<DerivedHandle<()>>>>;

/// Case BA: a scoped child kept by its run's value lives exactly as long as that value (spec §10.2).
#[lithia::test]
async fn case_ba_a_scoped_child_lives_as_long_as_the_value() {
    let tick: SourceHandle<u32> = node!(0);
    let other: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let holder: DerivedHandle<Slot> = node!(|tick| {
        let _ = tick.get();
        Arc::new(Mutex::new(Some(
            node!(|other| {
                let _ = other.get();
                runs.update(bump);
            })
            .scoped(),
        )))
    }); // the run releases the child at once
    lithia::flush().await;
    other.set(1);
    lithia::flush().await;
    assert_eq!((*runs.get(), lithia::testing::live_nodes().await), (2, base + 2));
    let slot: Slot = (*holder.get()).clone();
    drop(slot.lock().unwrap().take());
    assert_eq!(lithia::testing::live_nodes().await, base + 1); // the value let go of it, so it is gone
    other.set(2);
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}

struct Widget {
    watch: DerivedHandle<()>,
}

impl Widget {
    fn new(count: &SourceHandle<u32>, runs: &SourceHandle<u32>) -> Widget {
        let (count, runs): (SourceHandle<u32>, SourceHandle<u32>) = (count.clone(), runs.clone());
        Widget {
            watch: node!(|count| {
                let _ = count.get();
                runs.update(bump);
            })
            .scoped(),
        }
    }
}

/// Case BB: an effect owned by a struct field through `.scoped()` (spec §10.2).
#[lithia::test]
async fn case_bb_a_scoped_field() {
    let count: SourceHandle<u32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let widget: Widget = Widget::new(&count, &runs);
    lithia::flush().await;
    count.set(1);
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
    drop(widget); // stops the effect
    count.set(2);
    lithia::flush().await;
    assert_eq!((*runs.get(), lithia::testing::live_nodes().await), (2, base));
    let widget: Widget = Widget::new(&count, &runs);
    lithia::flush().await;
    let kept: DerivedHandle<()> = widget.watch.clone();
    drop(widget);
    count.set(3);
    lithia::flush().await;
    assert_eq!(*runs.get(), 4); // the clone keeps it running
    assert!(kept.node.state().get() == State::Ready, "no ghost");
    drop(kept);
    assert_eq!(lithia::testing::live_nodes().await, base);
}
