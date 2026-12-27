// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `load`: a value written to a node from outside once a future gives it. A write at the call, which awaits its value in
//! a task of its own and lands it as `set` would, unless a later write came (spec §3.3, §3.6, §3.7).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::testing::settled;
use lithia::{DerivedHandle, DisposedError, Failure, Setter, SourceHandle, State, Writable, node};
use lithia_test::until;
use tokio::sync::Notify;

/// A load that gives `value` once its gate opens, and notes when it drops.
struct Gated {
    gate: Arc<Notify>,
    dropped: Arc<AtomicU32>,
}

/// Counts its drop.
struct CountsDrop(Arc<AtomicU32>);

impl Drop for CountsDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Gated {
    fn new() -> Gated {
        Gated { gate: Arc::new(Notify::new()), dropped: Arc::default() }
    }

    fn gives(&self, value: u32) -> impl Future<Output = u32> + Send + use<> {
        let (gate, held): (Arc<Notify>, CountsDrop) = (self.gate.clone(), CountsDrop(self.dropped.clone()));
        async move {
            let _held: CountsDrop = held;
            gate.notified().await;
            value
        }
    }

    fn opens(&self) {
        self.gate.notify_one();
    }

    fn has_dropped(&self) -> bool {
        self.dropped.load(Ordering::SeqCst) > 0
    }
}

fn state(node: &SourceHandle<u32>) -> State {
    *node.node.state().get()
}

fn why(node: &SourceHandle<u32>) -> Option<String> {
    let error: Option<Arc<Failure>> = (*node.node.error().get()).clone();
    error.map(|failure: Arc<Failure>| failure.message.clone())
}

#[lithia::test]
async fn a_loaded_value_lands_once_it_is_there_and_the_old_one_shows_until_then() {
    let node: SourceHandle<u32> = node!(1);
    let runs: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|node| runs.lock().unwrap().push(*node.get()));
    let load: Gated = Gated::new();
    node.load(load.gives(2));
    // `flush` waits for no load, as for no suspended run.
    lithia::flush().await;
    assert_eq!((state(&node), *node.get()), (State::Pending, 1));
    load.opens();
    settled(&node).await;
    assert_eq!((state(&node), *node.get()), (State::Ready, 2));
    // An equal value ends the wait, and reruns no reader of the value.
    node.load(async { 2 });
    settled(&node).await;
    assert_eq!(state(&node), State::Ready);
    assert_eq!(*runs.lock().unwrap(), [1, 2]);
}

/// A node without a block has a state only for what it awaits: its readers rerun as a load starts and as it lands, and
/// those of the value for the value alone (spec §7.6).
#[lithia::test]
async fn a_reader_of_a_plain_nodes_state_reruns_as_its_load_starts_and_as_it_lands() {
    let node: SourceHandle<u32> = node!(1);
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let values: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _state: DerivedHandle<()> = node!(|node.node.state() as state| states.lock().unwrap().push(*state.get()));
    let _value: DerivedHandle<()> = node!(|node| values.lock().unwrap().push(*node.get()));
    lithia::flush().await;
    let load: Gated = Gated::new();
    node.load(load.gives(1));
    lithia::flush().await;
    load.opens();
    settled(&node).await;
    lithia::flush().await;
    assert_eq!(*states.lock().unwrap(), [State::Ready, State::Pending, State::Ready]);
    assert_eq!(*values.lock().unwrap(), [1], "an equal value reruns none");
    node.load(Gated::new().gives(7));
    node.set(3);
    lithia::flush().await;
    assert_eq!(*values.lock().unwrap(), [1, 3]);
    assert_eq!(states.lock().unwrap().len(), 3, "a load dropped in the poll that made it was never shown");
}

#[lithia::test]
async fn a_later_write_drops_a_load_equal_to_the_value_or_not() {
    let node: SourceHandle<u32> = node!(1);
    for (written, equal) in [(5, false), (5, true)] {
        let load: Gated = Gated::new();
        node.load(load.gives(2));
        lithia::flush().await;
        assert_eq!(*node.get() == written, equal);
        node.set(written);
        until(|| load.has_dropped()).await;
        settled(&node).await;
        assert_eq!((state(&node), *node.get()), (State::Ready, 5));
    }
    // So does another load, and `update`.
    let (first, second): (Gated, Gated) = (Gated::new(), Gated::new());
    node.load(first.gives(2));
    lithia::flush().await;
    node.load(second.gives(3));
    until(|| first.has_dropped()).await;
    assert_eq!(state(&node), State::Pending);
    node.update(|value: &u32| value + 1);
    until(|| second.has_dropped()).await;
    settled(&node).await;
    assert_eq!((state(&node), *node.get()), (State::Ready, 6));
}

#[lithia::test]
async fn a_load_that_panics_fails_its_node_which_keeps_its_value_until_a_write() {
    let node: SourceHandle<u32> = node!(1);
    node.load(async { if std::hint::black_box(true) { panic!("no such user") } else { 2 } });
    settled(&node).await;
    lithia::flush().await;
    assert_eq!((state(&node), *node.get()), (State::Failed, 1));
    assert!(why(&node).is_some_and(|why: String| why.contains("no such user")));
    // Loading anew it is `Pending`, its error kept until the value comes (spec §3.4).
    let load: Gated = Gated::new();
    node.load(load.gives(1));
    lithia::flush().await;
    assert_eq!((state(&node), why(&node).is_some()), (State::Pending, true));
    load.opens();
    settled(&node).await;
    lithia::flush().await;
    assert_eq!((state(&node), why(&node)), (State::Ready, None), "a success, equal as the value is");
    node.load(async { if std::hint::black_box(true) { panic!("gone") } else { 2 } });
    settled(&node).await;
    node.set(1);
    lithia::flush().await;
    assert_eq!((state(&node), why(&node)), (State::Ready, None), "and so is a write");
}

/// A comparator is the user's code too: one that panics as a value arrives fails the node, as it would in a body.
#[lithia::test]
async fn a_comparator_that_panics_as_a_loaded_value_arrives_fails_the_node() {
    let node: SourceHandle<u32> = node!(1, { equals: |_: &u32, next: &u32| { assert!(*next != 2, "two"); false } });
    node.load(async { 2 });
    settled(&node).await;
    lithia::flush().await;
    assert_eq!((state(&node), *node.get()), (State::Failed, 1));
    node.load(async { 3 });
    settled(&node).await;
    lithia::flush().await;
    assert_eq!((state(&node), *node.get()), (State::Ready, 3));
}

#[lithia::test]
async fn a_load_keeps_no_node_alive_and_ends_with_it() {
    let load: Gated = Gated::new();
    let node: SourceHandle<u32> = node!(1);
    node.load(load.gives(2));
    lithia::flush().await;
    drop(node);
    until(|| load.has_dropped()).await;

    let load: Gated = Gated::new();
    let node: SourceHandle<u32> = node!(1);
    node.load(load.gives(2));
    lithia::flush().await;
    lithia::dispose(&node);
    until(|| load.has_dropped()).await;
    assert!(matches!(node.try_load(async { 3 }), Err(DisposedError)));
    let refused: Result<(), Box<dyn std::any::Any + Send>> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| node.load(async { 3 })));
    assert!(refused.is_err(), "`load` on a disposed node panics, as `set` does");
}

#[lithia::test]
async fn a_load_of_a_fed_node_stops_what_feeds_it() {
    let (feed, output): (Gated, Gated) = (Gated::new(), Gated::new());
    let (own, for_output) = (feed.gives(1), output.gives(1));
    let host = node!((last: u32) { emit { node: own }; emit { last: for_output } });
    lithia::flush().await;
    host.node.load(async { 7 });
    until(|| feed.has_dropped() && *host.node.get() == 7).await;
    lithia::flush().await;
    assert_eq!((*host.node.state().get(), state(&host.last)), (State::Ready, State::Pending));
    output.opens();
    until(|| (*host.last.get(), state(&host.last)) == (1, State::Ready)).await;

    let running: Gated = Gated::new();
    let block = running.gives(1);
    let fed: SourceHandle<u32> = node!(async move {
        emit { node: 5 };
        emit { node: block.await };
    });
    until(|| *fed.get() == 5).await;
    let load: Gated = Gated::new();
    fed.load(load.gives(8));
    until(|| running.has_dropped()).await;
    until(|| (*fed.get(), state(&fed)) == (5, State::Pending)).await;
    load.opens();
    settled(&fed).await;
    assert_eq!(*fed.get(), 8);
}

#[lithia::test]
async fn a_load_of_an_output_is_that_outputs_alone() {
    let (a, b): (Gated, Gated) = (Gated::new(), Gated::new());
    let (for_a, for_b) = (a.gives(1), b.gives(2));
    let host = node!((a, b) { emit { a: for_a, b: for_b } });
    lithia::flush().await;
    let (from_outside, other): (Gated, Gated) = (Gated::new(), Gated::new());
    host.a.load(from_outside.gives(9));
    until(|| a.has_dropped()).await;
    lithia::flush().await;
    assert_eq!(
        (state(&host.a), state(&host.b), *host.node.state().get()),
        (State::Pending, State::Pending, State::Ready)
    );
    b.opens();
    until(|| *host.b.get() == 2).await;
    // A write to the host-node's own value ends its block, which owns no load brought from outside.
    host.node.set(());
    from_outside.opens();
    until(|| *host.a.get() == 9).await;
    settled(&host).await;
    // On a host-node without a block too.
    let plain = node!((a: u32, b: u32) { emit { a: 1, b: 2 } });
    plain.a.load(other.gives(3));
    lithia::flush().await;
    assert_eq!((state(&plain.a), state(&plain.b)), (State::Pending, State::Ready));
    other.opens();
    settled(&plain).await;
    assert_eq!((*plain.a.get(), *plain.b.get()), (3, 2));
}

/// Loads through whatever writes a node of `u32`s.
fn load_seven(node: &impl Writable<Value = u32>) -> Result<(), DisposedError> {
    node.load(async { 6 });
    node.try_load(std::future::ready(7))
}

#[lithia::test]
async fn whatever_sets_a_node_loads_it() {
    let node: SourceHandle<u32> = node!(0);
    let setter: Setter<u32> = node.setter();
    let host = node!((out: u32) { emit { out: 0 }; 0u32 });
    setter.load(async { 1 });
    until(|| *node.get() == 1).await;
    assert!(load_seven(&node).is_ok());
    until(|| *node.get() == 7).await;
    node.set(0);
    assert!(load_seven(&setter).is_ok() && load_seven(&host.out).is_ok() && load_seven(&host).is_ok());
    settled(&node).await;
    settled(&host).await;
    assert_eq!((*node.get(), *host.out.get(), *host.node.get()), (7, 7, 7));
    host.setter().node.load(async { 8 });
    until(|| *host.node.get() == 8).await;
}

#[lithia::test]
async fn a_body_loads_a_node_as_it_writes_one() {
    let n: SourceHandle<u32> = node!(1);
    let target: SourceHandle<u32> = node!(0);
    let _writer: DerivedHandle<()> = node!(|n| {
        let value: u32 = *n.get();
        target.load(async move { value * 10 });
    });
    until(|| *target.get() == 10).await;
    n.set(2);
    until(|| *target.get() == 20).await;
    let refused: Result<(), Box<dyn std::any::Any + Send>> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            n.update(|value: &u32| {
                target.load(async { 1 });
                *value
            })
        }));
    assert!(refused.is_err(), "a write inside a closure that may not write panics (spec §6.1)");
}

#[test]
fn a_load_runs_on_the_callers_runtime_or_the_nodes_and_fails_with_its_runtime() {
    let runtime: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("a runtime");
    // A plain node made outside every runtime has none of its own.
    let node: SourceHandle<u32> = node!(1);
    let refused: Result<(), Box<dyn std::any::Any + Send>> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| node.load(async { 3 })));
    assert!(refused.is_err());
    assert_eq!((*node.get(), state(&node)), (1, State::Ready), "refused before it wrote anything");
    // One a block feeds has: a thread outside every runtime loads it there.
    let fed: SourceHandle<u32> = runtime.block_on(async { node!(async { 1 }) });
    fed.load(async { 3 });
    runtime.block_on(until(|| *fed.get() == 3));
    let load: Gated = Gated::new();
    runtime.block_on(async { node.load(load.gives(2)) });
    drop(runtime);
    assert!(load.has_dropped());
    assert_eq!((*node.get(), state(&node)), (1, State::Failed));
    assert_eq!(why(&node).as_deref(), Some("runtime shut down"));
}

/// How a body that reads a node writes to it once it has waited.
#[derive(Clone, Copy, Debug, PartialEq)]
enum WritesAfterAWait {
    AwaitThenSet,
    Load,
}

/// A load called in a body carries the writers of the chain it was called on: one of a node the body reads is cut, as a
/// `set` after an `.await` is (spec §7.4).
#[lithia::test]
async fn a_load_in_a_body_of_a_node_it_reads_is_cut_as_an_await_and_a_set_are() {
    for how in [WritesAfterAWait::AwaitThenSet, WritesAfterAWait::Load] {
        let a: SourceHandle<u32> = node!(1);
        let to_a: Setter<u32> = a.setter();
        let runs: Arc<AtomicU32> = Arc::default();
        let writer: DerivedHandle<()> = node!(async |a| {
            let n: u32 = *a.get();
            // Not the test's end: a loop that goes on is stopped here.
            assert!(runs.fetch_add(1, Ordering::SeqCst) < 50, "the loop goes on");
            match *how {
                WritesAfterAWait::AwaitThenSet => {
                    tokio::task::yield_now().await;
                    to_a.set(n + 1);
                }
                WritesAfterAWait::Load => to_a.load(async move {
                    tokio::task::yield_now().await;
                    n + 1
                }),
            }
        });
        let reader: DerivedHandle<u32> = node!(|a| *a.get() * 10);
        settled(&writer).await;
        a.set(10);
        settled(&writer).await;
        settled(&reader).await;
        assert_eq!((*a.get() * 10, *writer.node.state().get()), (*reader.get(), State::Ready), "{how:?}");
    }
}

/// The own value of a node whose block hands its loads over in the call is written or loaded before that block's run has
/// started: its outputs get what they await, and the code of their loads writes to nothing else (spec §3.6, §3.7 rule 4).
#[lithia::test]
async fn a_write_of_the_own_value_before_the_block_starts_leaves_what_the_outputs_await() {
    for is_loaded in [false, true] {
        let host = node!((a: u32, b: u32, c: u32) {
            emit { node: async { 7 }, a: async { 8 }, b: async move {
                emit { c: 1 };
                9
            } }
        });
        if is_loaded {
            host.node.load(async { 5 });
        } else {
            host.node.set(5);
        }
        settled(&host).await;
        until(|| *host.node.state().get() == State::Ready).await;
        until(|| (state(&host.a), state(&host.b)) == (State::Ready, State::Ready)).await;
        assert_eq!((*host.node.get(), *host.a.get(), *host.b.get()), (5, 8, 9), "is loaded {is_loaded}");
        assert_eq!((*host.c.get(), state(&host.c)), (0, State::Pending), "is loaded {is_loaded}");
    }
}

/// A load ends its node's failure as any write does: a child the failure failed is told at the call, not once the load has
/// landed (spec §3.4, §9.2).
#[lithia::test]
async fn a_load_of_a_failed_node_ends_its_childrens_failure_at_the_call() {
    let a: SourceHandle<u32> = node!(1);
    let child: DerivedHandle<u32> = node!(|a| *a.get() + 1, { resilience: lithia::resilience::NONE });
    a.load(async {
        tokio::task::yield_now().await;
        panic!("no value")
    });
    until(|| *child.node.state().get() == State::Failed).await;
    let gated: Gated = Gated::new();
    a.load(gated.gives(3));
    until(|| *child.node.state().get() != State::Failed).await;
    assert_eq!(state(&a), State::Pending);
    gated.opens();
    until(|| (*child.get(), *child.node.state().get()) == (4, State::Ready)).await;
}
