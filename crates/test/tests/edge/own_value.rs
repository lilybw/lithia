// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's own value as its output `node`: emitted anywhere in a body, beside its outputs, by the value a body
//! returns, or not at all (spec §3.6, §3.7, §4.4).

use std::fmt::Debug;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, NodeValue, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::{Notify, mpsc};

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

/// A type with no default.
#[derive(Clone, Debug, PartialEq)]
struct Meters(u32);

/// Returns nothing, which only its type says.
fn log(_: u32) {}

async fn doubled(n: u32) -> u32 {
    n * 2
}

async fn logged(_: u32) {}

#[lithia::test]
async fn a_node_emit_is_visible_at_once_and_a_returned_value_follows_it() {
    let n: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let b: DerivedHandle<u32> = node!(|n| {
        emit { node: *n.get() };
        gate.notified().await;
        *n.get() + 10
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|b| seen.lock().unwrap().push(*b.get()));
    until(|| *b.get() == 1).await;
    // An item, so no longer pending while the run goes on, once the poll has released it.
    until(|| b.node.state().get() == State::Ready).await;
    until(|| seen.lock().unwrap().contains(&1)).await;
    gate.notify_one();
    until(|| seen.lock().unwrap().contains(&11)).await;
    assert_eq!(*b.get(), 11, "the returned value is the run's last item");
}

#[lithia::test]
async fn a_body_that_emits_its_node_and_returns_nothing_emits_nothing_more() {
    let n: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let ended: Arc<AtomicU32> = Arc::default();
    let effect: DerivedHandle<()> = node!(|n| {
        let _: u32 = *n.get();
        emit { node: () };
        gate.notified().await;
        ended.fetch_add(1, Ordering::SeqCst);
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let reader: DerivedHandle<()> = node!(|effect| {
        effect.get();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    until(|| count(&runs) == 1).await;
    gate.notify_one();
    until(|| count(&ended) == 1).await;
    lithia::testing::settled(&effect).await;
    lithia::testing::settled(&reader).await;
    assert_eq!(count(&runs), 1, "the run's one `()` is the one it emitted");
}

#[lithia::test]
async fn a_node_emit_beside_outputs_commits_with_them() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (twice) { emit { node: *n.get(), twice: *n.get() * 2 } });
    let pairs: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|b, b.twice| pairs.lock().unwrap().push((*b.node.get(), *b.twice.get())));
    for v in 2..6 {
        n.set(v);
        lithia::flush().await;
    }
    assert_eq!(pairs.lock().unwrap().last(), Some(&(5, 10)));
    for (value, twice) in pairs.lock().unwrap().iter() {
        assert_eq!(*twice, value * 2, "never one part of an emit without the other");
    }
}

#[lithia::test]
async fn a_node_emit_changes_no_output_and_an_outputs_emit_not_the_node() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (odd: u32) {
        if n.get() % 2 == 1 {
            emit { odd: *n.get() };
        } else {
            emit { node: *n.get() };
        }
    });
    let (own, odd): (Arc<AtomicU32>, Arc<AtomicU32>) = (Arc::default(), Arc::default());
    let _own_reader: DerivedHandle<()> = node!(|b| {
        b.node.get();
        own.fetch_add(1, Ordering::SeqCst);
    });
    let _odd_reader: DerivedHandle<()> = node!(|b.odd| {
        b.odd.get();
        odd.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    let before: (u32, u32) = (count(&own), count(&odd));
    n.set(2);
    lithia::flush().await;
    assert_eq!((*b.node.get(), *b.odd.get()), (2, 1));
    assert_eq!((count(&own), count(&odd)), (before.0 + 1, before.1), "only the node's own readers");
    n.set(3);
    lithia::flush().await;
    assert_eq!((*b.node.get(), *b.odd.get()), (2, 3));
    assert_eq!((count(&own), count(&odd)), (before.0 + 1, before.1 + 1), "only the output's readers");
}

#[lithia::test]
async fn a_node_emit_equal_to_the_value_changes_nothing() {
    let n: SourceHandle<u32> = node!(1);
    let tens: DerivedHandle<u32> =
        node!(|n| { emit { node: *n.get() } }, { equals: |a: &u32, b: &u32| a / 10 == b / 10 });
    let runs: Arc<AtomicU32> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|tens| {
        tens.get();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    n.set(5);
    lithia::flush().await;
    assert_eq!((*tens.get(), count(&runs)), (0, 1), "compared by the node's `equals`, as a returned value is");
    n.set(15);
    lithia::flush().await;
    assert_eq!((*tens.get(), count(&runs)), (15, 2));
}

/// Of the values an emit names, the node's own like an output's, those written before a comparator panics stay.
#[lithia::test]
async fn an_emit_whose_comparison_panics_leaves_what_it_wrote_before() {
    let n: SourceHandle<u32> = node!(1);
    let at_node = node!(|n| (out: u32) {
        emit { node: *n.get(), out: *n.get() };
    }, { init: 0, equals: |old: &u32, new: &u32| { assert!(*new != 2, "two"); old == new } });
    let at_output = node!(|n| (out: u32 { init: 0, equals: |old: &u32, new: &u32| { assert!(*new != 2, "two"); old == new } }) {
        emit { node: *n.get(), out: *n.get() };
    });
    lithia::flush().await;
    assert_eq!((*at_node.node.get(), *at_node.out.get()), (1, 1));
    assert_eq!((*at_output.node.get(), *at_output.out.get()), (1, 1));
    n.set(2);
    lithia::testing::settled(&at_node).await;
    lithia::testing::settled(&at_output).await;
    assert_eq!((*at_node.node.state().get(), *at_output.node.state().get()), (State::Failed, State::Failed));
    assert_eq!((*at_node.node.get(), *at_node.out.get()), (1, 1), "the output comes after the panic");
    assert_eq!((*at_output.node.get(), *at_output.out.get()), (2, 1), "the node's value was written before");
}

/// Where a body waits, mid-poll, for a write from another thread to supersede its run.
struct Superseded {
    to_writer: std::sync::mpsc::Sender<()>,
    at_body: std::sync::mpsc::Receiver<()>,
}

impl Superseded {
    /// Has `input` set to `next` from another thread, and waits until it is.
    fn wait(&self) {
        self.to_writer.send(()).unwrap();
        self.at_body.recv().unwrap();
    }
}

/// A thread that sets `input` to `next` once a body waits for it, and what that body waits with.
fn supersede(input: SourceHandle<u32>, next: u32) -> (std::thread::JoinHandle<()>, Arc<Mutex<Superseded>>) {
    let (to_writer, at_writer): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) =
        std::sync::mpsc::channel();
    let (to_body, at_body): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let writer: std::thread::JoinHandle<()> = std::thread::spawn(move || {
        at_writer.recv().unwrap();
        input.set(next);
        to_body.send(()).unwrap();
    });
    (writer, Arc::new(Mutex::new(Superseded { to_writer, at_body })))
}

#[lithia::test]
async fn a_node_emit_from_a_superseded_run_is_refused() {
    let n: SourceHandle<u32> = node!(0);
    let (writer, superseded): (std::thread::JoinHandle<()>, Arc<Mutex<Superseded>>) = supersede(n.clone(), 2);
    let b: DerivedHandle<u32> = node!(async |n| {
        if *n.get() == 1 {
            superseded.lock().unwrap().wait();
            emit { node: 7 };
        }
    }, { init: 100 });
    lithia::testing::settled(&b).await;
    n.set(1);
    while !writer.is_finished() {
        tokio::task::yield_now().await;
    }
    writer.join().unwrap();
    lithia::testing::settled(&b).await;
    assert_eq!(*b.get(), 100, "the superseded run's emit never landed");
}

/// A run that took over propagation windows is unprotected by an emit of its node's own value, equal ones too, so a
/// body that never ends is superseded by the next input once it has emitted (spec §7.3 item 4).
#[lithia::test]
async fn a_node_emit_ends_the_protection_of_a_run_that_took_over() {
    let n: SourceHandle<u32> = node!(0);
    let polled: Arc<AtomicU32> = Arc::default();
    let b: DerivedHandle<u32> = node!(async |n| {
        let v: u32 = *n.get();
        emit { node: if v == 2 { 2 } else { 7 } };
        polled.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
    }, { init: 7 });
    until(|| count(&polled) == 1).await;
    n.set(1);
    until(|| count(&polled) == 2).await;
    n.set(2);
    until(|| *b.get() == 2).await;
    lithia::dispose(&b);
}

#[lithia::test]
async fn a_run_that_emits_nothing_leaves_the_value_and_ends_pending_and_an_error() {
    let n: SourceHandle<u32> = node!(1);
    let filter: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 13, "unlucky");
        if n.get() > 3 {
            emit { node: *n.get() }
        }
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|filter| {
        filter.get();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    assert_eq!(*filter.get(), 0, "its type's default until it emits");
    assert!(filter.node.state().get() == State::Ready, "its first run completed, emitting nothing");
    let before: u32 = count(&runs);
    n.set(5);
    lithia::flush().await;
    assert_eq!((*filter.get(), count(&runs)), (5, before + 1));
    n.set(2);
    lithia::flush().await;
    assert_eq!((*filter.get(), count(&runs)), (5, before + 1), "filtered: no reader ran");
    n.set(13);
    lithia::flush().await;
    assert!(filter.node.state().get() == State::Failed && filter.node.error().get().is_some());
    n.set(3);
    lithia::flush().await;
    assert!(filter.node.state().get() == State::Ready && filter.node.error().get().is_none());
    assert_eq!(*filter.get(), 5);
}

#[lithia::test]
async fn a_run_that_awaits_and_then_emits_nothing_ends_pending_and_an_error() {
    let n: SourceHandle<u32> = node!(13);
    let filter: DerivedHandle<u32> = node!(|n| {
        let x: u32 = *n.get();
        tokio::task::yield_now().await;
        assert!(x != 13, "unlucky");
        if x > 3 {
            emit { node: x }
        }
    });
    until(|| filter.node.state().get() == State::Failed).await;
    n.set(2);
    until(|| filter.node.state().get() == State::Ready).await;
    assert!(filter.node.error().get().is_none());
    assert_eq!(*filter.get(), 0, "its type's default until it emits");
}

#[lithia::test]
async fn a_block_that_emits_its_node_feeds_it_until_a_write_from_outside_stops_it() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let feed: SourceHandle<u32> = node!(async move {
        while let Some(x) = rx.recv().await {
            emit { node: x }
        }
    });
    assert!(feed.node.state().get() == State::Pending);
    for x in 1..4 {
        tx.send(x).unwrap();
        until(|| *feed.get() == x && feed.node.state().get() == State::Ready).await;
        assert!(!tx.is_closed(), "the block's own emits do not stop it");
    }
    feed.set(100);
    until(|| tx.is_closed()).await;
    lithia::testing::settled(&feed).await;
    assert_eq!(*feed.get(), 100, "the block stopped, and its receiver went with it");
}

/// A write to a feed's own value stops it with outputs as without: they keep the values they have, and a write to one
/// of them stops nothing (spec §3.7 rule 4, §8).
#[lithia::test]
async fn a_write_from_outside_stops_a_feed_that_has_outputs() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let feed = node!((last: u32, never: u32) async move {
        while let Some(x) = rx.recv().await {
            emit { node: x, last: x };
            if x > 5 {
                emit { never: x };
            }
        }
    });
    tx.send(1).unwrap();
    until(|| *feed.node.get() == 1).await;
    feed.last.set(50);
    lithia::flush().await;
    assert_eq!(
        (*feed.node.get(), *feed.last.get(), tx.is_closed()),
        (1, 50, false),
        "a write to an output stops nothing"
    );
    feed.node.set(100);
    until(|| tx.is_closed()).await;
    lithia::testing::settled(&feed).await;
    assert_eq!((*feed.node.get(), *feed.last.get(), *feed.never.get()), (100, 50, 0));
    let states: (State, State, State) =
        (*feed.node.state().get(), *feed.last.node.state().get(), *feed.never.node.state().get());
    assert_eq!(states, (State::Ready, State::Ready, State::Pending), "an output that never had a value awaits one");
}

/// A write to the own value of a feed with outputs stops its block from inside the block too: what it emits after that
/// is refused, and it goes no further than its next `.await` (spec §3.7 rule 4, §7.3 item 5).
#[lithia::test]
async fn a_feed_with_outputs_that_writes_its_own_node_stops_itself() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let handle: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
    let went_on: Arc<AtomicU32> = Arc::default();
    let feed = node!((last: u32) async {
        emit { node: 1, last: 1 };
        gate.notified().await;
        let own: SourceHandle<u32> = handle.lock().unwrap().take().expect("handed in");
        own.set(9);
        emit { node: 2, last: 2 };
        tokio::task::yield_now().await;
        went_on.fetch_add(1, Ordering::SeqCst);
    });
    until(|| *feed.last.get() == 1).await;
    *handle.lock().unwrap() = Some(feed.node.handle().clone());
    gate.notify_one();
    until(|| *feed.node.get() == 9).await;
    lithia::testing::settled(&feed).await;
    assert_eq!((*feed.node.get(), *feed.last.get(), count(&went_on)), (9, 1, 0));
    assert!(feed.node.state().get() == State::Ready);
}

/// A write to the own value of a feed with outputs before its block has started leaves the block never to start: its
/// outputs keep their `init`, `Pending` until something else gives them a value (spec §3.7 rules 4 and 5, §8).
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_write_before_the_block_of_a_feed_with_outputs_starts_leaves_it_unstarted() {
    let started: Arc<AtomicU32> = Arc::default();
    let feed = node!((last: u32 { init: 7 }) async {
        started.fetch_add(1, Ordering::SeqCst);
        emit { node: 1, last: 1 };
    });
    feed.node.set(5); // in the poll that made the node, on the runtime's one thread
    lithia::flush().await;
    lithia::testing::settled(&feed).await;
    assert_eq!((*feed.node.get(), *feed.last.get(), count(&started)), (5, 7, 0));
    assert_eq!((*feed.node.state().get(), *feed.last.node.state().get()), (State::Ready, State::Pending));
    feed.last.set(8);
    lithia::flush().await;
    assert_eq!((*feed.last.get(), *feed.last.node.state().get()), (8, State::Ready));
}

/// A write to a failed feed's own value clears its failure, and that of the outputs that failed with it (spec §3.4, §3.7
/// rules 4, 5).
#[lithia::test]
async fn a_write_clears_the_failure_of_a_feed_that_has_outputs() {
    let feed = node!((last: u32 { resilience: NONE }, first: u32 { resilience: NONE }) async {
        emit { last: 3, first: 1 };
        assert!(a_hundred() < 100, "the block fails");
        1u32
    });
    lithia::testing::settled(&feed).await;
    assert!(feed.last.node.state().get() == State::Failed && feed.last.node.error().get().is_some());
    feed.last.set(4);
    lithia::flush().await;
    assert!(feed.node.state().get() == State::Failed && feed.first.node.state().get() == State::Failed);
    feed.node.set(6);
    lithia::flush().await;
    assert!(feed.last.node.state().get() == State::Ready && feed.last.node.error().get().is_none());
    assert!(feed.first.node.state().get() == State::Ready && feed.first.node.error().get().is_none());
    assert_eq!((*feed.node.get(), *feed.last.get(), *feed.first.get()), (6, 4, 1));
}

#[lithia::test]
async fn a_feed_that_ends_without_emitting_is_ready_with_its_init() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let feed: SourceHandle<u32> = node!(async move {
        while let Some(x) = rx.recv().await {
            emit { node: x }
        }
    }, { init: 7 });
    lithia::flush().await;
    assert!(feed.node.state().get() == State::Pending);
    drop(tx);
    until(|| feed.node.state().get() == State::Ready).await;
    assert_eq!((*feed.get(), feed.node.error().get().is_none()), (7, true));
}

/// What a run emitted before it was superseded stays, and reaches the children though the run after emits nothing
/// (spec §3.6, §7.3 item 4).
#[lithia::test]
async fn children_see_a_superseded_runs_emit_though_the_next_run_emits_nothing() {
    let n: SourceHandle<u32> = node!(0);
    let (writer, superseded): (std::thread::JoinHandle<()>, Arc<Mutex<Superseded>>) = supersede(n.clone(), 2);
    let b: DerivedHandle<u32> = node!(async |n| {
        if *n.get() == 1 {
            emit { node: 7 };
            superseded.lock().unwrap().wait(); // mid-poll, after its emit
        }
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let reader: DerivedHandle<()> = node!(|b| seen.lock().unwrap().push(*b.get()));
    lithia::testing::settled(&reader).await;
    n.set(1);
    while !writer.is_finished() {
        tokio::task::yield_now().await;
    }
    writer.join().unwrap();
    lithia::testing::settled(&b).await;
    lithia::testing::settled(&reader).await;
    assert_eq!((*b.get(), seen.lock().unwrap().last().copied()), (7, Some(7)));
}

#[lithia::test]
async fn a_source_host_nodes_value_starts_with_what_its_body_emits() {
    // Emitted on every path, or returned: neither `init` nor a default is needed.
    let emitted = node!((a) { emit { node: Meters(1), a: 2u32 }; });
    let returned = node!((a) {
        emit { a: 2u32 };
        if a_hundred() > 100 {
            emit { node: Meters(0) };
        }
        Meters(3)
    });
    assert_eq!((emitted.node.get().0, *emitted.a.get(), returned.node.get().0), (1, 2, 3));
    // Not on every path: `init`, or the type's default.
    let given =
        node!((a) { if a_hundred() > 100 { emit { node: Meters(1) }; } emit { a: 2u32 }; }, { init: Meters(9) });
    let default = node!((a) { if a_hundred() > 100 { emit { node: 1u32 }; } emit { a: 2u32 }; });
    assert_eq!((given.node.get().0, *default.node.get()), (9, 0));
    // Several emits, the later kept, and one its `equals` finds equal changes nothing.
    let tens =
        node!((a) { emit { node: 1u32 }; emit { node: 5, a: 0u32 }; }, { equals: |a: &u32, b: &u32| a / 10 == b / 10 });
    let last = node!((a) { emit { node: 1u32 }; emit { node: 5, a: 0u32 }; });
    assert_eq!((*tens.node.get(), *last.node.get()), (1, 5));
    last.node.set(7);
    assert_eq!(*last.node.get(), 7);
}

/// A block that emits its value is a body, a source node's: it runs at once, and its value is what a body's is, with
/// an empty output list as without one (spec §3.6, §3.7 rule 5).
#[lithia::test]
async fn a_blocks_value_is_what_it_emits() {
    let emitted: SourceHandle<u32> = node!({ emit { node: 1 } });
    let listed: SourceHandle<u32> = node!(() { emit { node: 1 } });
    let both: SourceHandle<u32> = node!({
        emit { node: 1 };
        a_hundred()
    });
    let early: SourceHandle<u32> = node!({
        if a_hundred() == 100 {
            emit { node: 4 };
            return;
        }
        emit { node: 5 };
    });
    let no_default: SourceHandle<Meters> = node!({ emit { node: Meters(2) } });
    assert_eq!((*emitted.get(), *listed.get(), *both.get(), *early.get(), no_default.get().0), (1, 1, 100, 4, 2));
    // Nothing emitted: its `init`, or its type's default, as for every body that publishes nothing.
    let default = node!({
        if a_hundred() < 100 {
            emit { node: 3u32 }
        }
    });
    let given = node!({ if a_hundred() < 100 { emit { node: Meters(3) } } }, { init: Meters(9) });
    assert_eq!((*default.get(), given.get().0), (0, 9));
    assert!(default.node.state().get() == State::Ready, "it runs at once");
    // Each emit is compared as a body's is.
    let tens: SourceHandle<u32> =
        node!({ emit { node: 1 }; emit { node: 5 }; }, { equals: |a: &u32, b: &u32| a / 10 == b / 10 });
    assert_eq!(*tens.get(), 1);
    tens.set(7);
    assert_eq!(*tens.get(), 1);
    tens.set(12);
    assert_eq!(*tens.get(), 12);
    // As a field, whose type an open value takes, and in a body, whose captures it reads.
    let fields = node!(wide: u64 = { emit { node: 3u32.into() } }, plain: { emit { node: 2u32 } });
    assert_eq!((*fields.wide.get(), *fields.plain.get()), (3, 2));
    let made: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|emitted| {
        let next: u32 = *emitted.get() + 1;
        vec![node!({ emit { node: next } })]
    });
    lithia::testing::settled(&made).await;
    assert_eq!(*made.get()[0].get(), 2);
}

fn a_hundred() -> u32 {
    100
}

/// What a macro call holds is the macro's: its name or an `.await` in it refuses no block run at once (spec §4.6).
#[lithia::test]
async fn a_block_run_at_once_leaves_a_macros_awaits_to_the_macro() {
    /// Takes its argument's value, as a `select!` that blocks the thread may.
    macro_rules! select {
        ($value:expr) => {
            $value
        };
    }
    /// Gives its argument to an async block, which awaits it.
    macro_rules! later {
        ($value:expr) => {
            async { $value }
        };
    }
    let selected: SourceHandle<u32> = node!({ emit { node: select!(a_hundred()) } });
    let host = node!((low: u32) { emit { low: select!(a_hundred()) } });
    assert_eq!((*selected.get(), *host.low.get()), (100, 100));

    let wrapped: SourceHandle<u32> = node!({
        let _unpolled = later!(doubled(1).await);
        emit { node: 1 }
    });
    let host = node!((low: u32) {
        let _unpolled = later!(doubled(1).await);
        emit { low: 2 }
    });
    assert_eq!((*wrapped.get(), *host.low.get()), (1, 2));

    let written: SourceHandle<&'static str> = node!({ emit { node: stringify!(x.await) } });
    let host = node!((low: &'static str) { emit { low: stringify!(x.await) } });
    assert!(written.get().contains("await") && host.low.get().contains("await"));
}

#[lithia::test]
async fn an_empty_output_list_declares_none() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let stopped: Arc<()> = Arc::new(());
    let held: std::sync::Weak<()> = Arc::downgrade(&stopped);
    let source: SourceHandle<u32> = node!(() async move {
        let _stopped: Arc<()> = stopped;
        gate.notified().await;
        1
    });
    lithia::flush().await;
    source.set(2);
    until(|| held.upgrade().is_none()).await;
    lithia::testing::settled(&source).await;
    assert_eq!(*source.get(), 2, "a write stops its block, as without the list");
    let value: SourceHandle<u32> = node!(() { 5 });
    let derived: DerivedHandle<u32> = node!(|value| () { *value.get() + 1 });
    lithia::flush().await;
    assert_eq!((*value.get(), *derived.get()), (5, 6));
}

/// A node of any value type, whose body emits it.
fn copy_of<T: NodeValue + Clone + Default>(from: &SourceHandle<T>) -> DerivedHandle<T> {
    node!(|from| { emit { node: (*from.get()).clone() } })
}

/// Checks that `node` settles at `expected`.
async fn settles<K: NodeValue + Debug + PartialEq>(node: &DerivedHandle<K>, expected: K) {
    lithia::testing::settled(node).await;
    assert_eq!(*node.get(), expected);
}

#[lithia::test]
async fn a_nodes_type_comes_from_its_emits_its_returned_value_or_a_written_type() {
    let n: SourceHandle<u32> = node!(7);
    // The emits fix it, and what the body returns, `()` or one more value, says how its runs end.
    settles(
        &node!(|n| {
            emit { node: *n.get() };
        }),
        7,
    )
    .await;
    settles(
        &node!(|n| {
            emit { node: 0 };
            *n.get()
        }),
        7,
    )
    .await;
    settles(
        &node!(|n| {
            emit { node: *n.get() };
            log(1)
        }),
        7,
    )
    .await;
    settles(
        &node!(|n| {
            emit { node: *n.get() };
            "8".parse().unwrap_or(0)
        }),
        8,
    )
    .await;
    settles(&node!(|n| if n.get() > 5 { emit { node: 1u32 } } else { emit { node: 2 } }), 1).await;
    settles(
        &node!(|n| {
            if n.get() > 5 {
                return 3u32;
            }
            emit { node: 1 };
            2
        }),
        3,
    )
    .await;
    settles(
        &node!(|n| {
            if n.get() < 5 {
                return;
            }
            emit { node: 4u8 };
        }),
        4u8,
    )
    .await;
    // An emit's value says its type, as whether it is awaited goes by it; one emitted after it may leave it open.
    let open: DerivedHandle<u64> = node!(|n| {
        emit { node: u64::from(*n.get()) - 1 };
        emit { node: (*n.get()).into() };
    });
    settles(&open, 7u64).await;
    let literal: DerivedHandle<i64> = node!(|n| {
        if n.get() > 5 {
            emit { node: 1 }
        }
    });
    settles(&literal, 1i64).await;
    // Written: after the parameters it is the node's, after an arrow the body's.
    settles(&node!(|n|: u64 { emit { node: (*n.get()).into() }; }), 7).await;
    settles(&node!(|n|: u64 { emit { node: 1 }; log(1); }), 1).await;
    settles(&node!(|n|: u64 { emit { node: 1 }; (*n.get()).into() }), 7).await;
    settles(
        &node!(|n| -> u64 {
            emit { node: 1 };
            (*n.get()).into()
        }),
        7,
    )
    .await;
    settles(
        &node!(|n| -> () {
            emit { node: *n.get() };
        }),
        7,
    )
    .await;
    settles(&copy_of(&n), 7).await;
    settles(
        &node!(|n| {
            emit { node: () };
            n.get();
        }),
        (),
    )
    .await;
}

/// A boxed function, which a value coerces to where its type is written.
type Doubling = Box<dyn Fn(u32) -> u32 + Send + Sync>;

/// A `Doubling` that a node starts with.
fn nothing() -> Doubling {
    Box::new(|_: u32| 0)
}

#[lithia::test]
async fn a_type_the_emits_leave_open_is_never_fixed_by_a_body_that_returns_nothing() {
    let n: SourceHandle<u32> = node!(7);
    // Only the type of `log(1)` says the body returns nothing; the annotation fixes the node's.
    let wide: DerivedHandle<u64> = node!(|n| {
        emit { node: u64::from(*n.get()) };
        log(1)
    });
    settles(&wide, 7u64).await;
    let awaited: DerivedHandle<u64> = node!(|n| {
        emit { node: u64::from(*n.get()) };
        logged(1).await
    });
    settles(&awaited, 7u64).await;
}

#[lithia::test]
async fn a_returned_value_coerces_to_the_written_type_as_an_emits_does() {
    let n: SourceHandle<u32> = node!(7);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let both: DerivedHandle<Doubling> = node!(|n|: Doubling {
        let by: u32 = *n.get();
        emit { node: Box::new(move |v: u32| v * by) };
        Box::new(move |v: u32| v + by)
    }, { init: nothing() });
    lithia::testing::settled(&both).await;
    assert_eq!(both.get()(3), 10);
    let waits: DerivedHandle<Doubling> = node!(async |n|: Doubling {
        let by: u32 = *n.get();
        emit { node: Box::new(move |v: u32| v * by) };
        gate.notified().await;
        Box::new(move |v: u32| v + by)
    }, { init: nothing() });
    until(|| waits.get()(3) == 21).await;
    gate.notify_one();
    until(|| waits.get()(3) == 10).await;
}

#[lithia::test]
async fn a_value_returned_from_a_macros_arm_is_the_runs_last_item() {
    let n: SourceHandle<u32> = node!(7);
    let early: DerivedHandle<u32> = node!(|n| {
        tokio::select! {
            biased;
            _ = async {} => return *n.get() + 1,
            _ = std::future::pending::<()>() => {}
        }
        emit { node: 1 };
        2
    });
    settles(&early, 8).await;
    // A `return` without a value in an arm, of a body of a written type that returns nothing.
    let plain: DerivedHandle<u32> = node!(|n|: u32 {
        emit { node: *n.get() };
        tokio::select! {
            biased;
            _ = async {} => { return; }
            _ = std::future::pending::<()>() => {}
        }
        emit { node: 1 };
    });
    settles(&plain, 7).await;
}

#[lithia::test]
async fn an_async_body_that_emits_its_node_is_typed_as_a_synchronous_one() {
    let n: SourceHandle<u32> = node!(7);
    settles(
        &node!(|n| {
            emit { node: doubled(*n.get()).await };
        }),
        14,
    )
    .await;
    settles(
        &node!(|n| {
            emit { node: 1 };
            doubled(*n.get()).await
        }),
        14,
    )
    .await;
    settles(
        &node!(|n| {
            emit { node: 1u32 };
            logged(*n.get()).await
        }),
        1,
    )
    .await;
    settles(
        &node!(async |n| {
            emit { node: *n.get() };
        }),
        7,
    )
    .await;
    settles(
        &node!(|n| async move {
            emit { node: *n.get() };
            9
        }),
        9,
    )
    .await;
    settles(&node!(async |n|: u64 { emit { node: (*n.get()).into() }; }), 7).await;
    settles(&node!(async |n|: u64 { emit { node: 1 }; (*n.get()).into() }), 7).await;
    settles(
        &node!(async |n| -> u64 {
            emit { node: 1 };
            (*n.get()).into()
        }),
        7,
    )
    .await;
    // A returned future is awaited, whatever it gives.
    settles(
        &node!(|n| {
            emit { node: 1 };
            doubled(*n.get())
        }),
        14,
    )
    .await;
    settles(
        &node!(|n| {
            emit { node: 1u32 };
            logged(*n.get())
        }),
        1,
    )
    .await;
    // A block, and one that never completes.
    let block: SourceHandle<u32> = node!(async {
        emit { node: 1 };
        doubled(4).await
    });
    lithia::testing::settled(&block).await;
    assert_eq!(*block.get(), 8);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let ticks: SourceHandle<u32> = node!(async {
        let mut n: u32 = 0;
        loop {
            n += 1;
            emit { node: n };
            gate.notified().await;
        }
    });
    until(|| *ticks.get() == 1).await;
    gate.notify_one();
    until(|| *ticks.get() == 2).await;
}

#[lithia::test]
async fn every_form_takes_a_node_emit() {
    let n: SourceHandle<u32> = node!(7);
    // A typed field gives its type to an emit whose own is open.
    let fields = node!(
        wide: u64 = |n| { emit { node: (*n.get()).into() } },
        fed: u64 = async { emit { node: 3u32.into() } },
        split: |n| (low: u32) { emit { node: *n.get() / 10, low: *n.get() % 10 } }
    );
    lithia::testing::settled(&fields.wide).await;
    lithia::testing::settled(&fields.fed).await;
    lithia::testing::settled(&fields.split).await;
    assert_eq!((*fields.wide.get(), *fields.fed.get()), (7, 3));
    assert_eq!((*fields.split.node.get(), *fields.split.low.get()), (0, 7));
    // A keyed one keeps its value where its body emits none.
    let rows: DerivedHandle<Vec<DerivedHandle<u32>>> = node!(|n| {
        let limit: u32 = *n.get();
        vec![node!(|n| { if *limit < 10 { emit { node: *n.get() + limit } } }, { key: 1u8 })]
    });
    lithia::testing::settled(&rows).await;
    assert_eq!(*rows.get()[0].get(), 14);
    n.set(20);
    lithia::testing::settled(&rows).await;
    assert_eq!(*rows.get()[0].get(), 14, "the reclaimed node's run emitted nothing");
    // In a macro's arms, and in a closure the body calls.
    let selected: DerivedHandle<u32> = node!(|n| tokio::select! { _ = async {} => emit { node: *n.get() } });
    let called: DerivedHandle<u32> = node!(|n| {
        let send = |v: u32| emit { node: v };
        send(*n.get());
    });
    settles(&selected, 20).await;
    settles(&called, 20).await;
}
