// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Emits as writes: what a poll releases when input waits for it, whom a release reaches after several emits, and what
//! an emit commits together (spec §3.7, §7.3 item 4, §7.6).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, State, node};

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

/// Writes `value` to `input` on a thread of its own and waits for it: input from outside, though a body calls it.
fn write_from_outside(input: &SourceHandle<u32>, value: u32) {
    std::thread::scope(|threads: &std::thread::Scope<'_, '_>| {
        threads.spawn(|| input.set(value));
    });
}

/// Input that arrives before every run's first emit never starves the readers or `flush`: a run that took over
/// releases what it emitted before the waiting input supersedes it (spec §7.3 item 4, Case BS).
#[lithia::test]
async fn a_host_node_whose_input_never_pauses_reaches_its_readers() {
    const BOUND: u32 = 200;
    let input: SourceHandle<u32> = node!(0);
    let feed: SourceHandle<u32> = input.clone();
    let seen: Arc<AtomicU32> = Arc::default();
    let reached: Arc<AtomicU32> = seen.clone();
    let host = node!(|input| (out: u32 { init: 0 }) {
        let value: u32 = *input.get();
        if value < BOUND && count(reached) < 3 {
            write_from_outside(feed, value + 1);
        }
        emit { out: value };
    });
    let _reader: DerivedHandle<u32> = node!(|host.out| {
        seen.fetch_add(1, Ordering::SeqCst);
        *host.out.get()
    });
    lithia::flush().await;
    lithia_test::until(|| count(&seen) >= 3 || *input.get() == BOUND).await;
    lithia::testing::settled(&host.out).await;
    assert!(*input.get() < BOUND, "the reader ran only once the input paused");
    assert_eq!(*host.out.get(), *input.get());
}

/// The same for a body that emits and suspends for good, whose runs end only as they are superseded: each run that took
/// over releases its poll first (spec §7.3 item 4, Case BS).
#[lithia::test]
async fn a_host_node_that_suspends_under_input_that_never_pauses_reaches_its_readers() {
    const BOUND: u32 = 200;
    let input: SourceHandle<u32> = node!(0);
    let feed: SourceHandle<u32> = input.clone();
    let seen: Arc<AtomicU32> = Arc::default();
    let reached: Arc<AtomicU32> = seen.clone();
    let host = node!(async |input| (out: u32 { init: 0 }) {
        let value: u32 = *input.get();
        if value < BOUND && count(reached) < 3 {
            write_from_outside(feed, value + 1);
        }
        emit { out: value };
        std::future::pending::<()>().await;
    });
    let _reader: DerivedHandle<u32> = node!(|host.out| {
        seen.fetch_add(1, Ordering::SeqCst);
        *host.out.get()
    });
    lithia::flush().await;
    lithia_test::until(|| count(&seen) >= 3 || *input.get() == BOUND).await;
    assert!(*input.get() < BOUND, "the reader ran only once the input paused");
    lithia_test::until(|| *host.out.get() == *input.get()).await;
    lithia::dispose(&host);
}

/// Input that waits for a run that took over supersedes it once the poll that emitted has released: its later emits
/// and its value land, whether the input came before its first emit or after it (spec §7.3 item 4).
#[lithia::test]
async fn a_run_that_took_over_lands_its_whole_poll_with_input_waiting() {
    for early in [true, false] {
        let input: SourceHandle<u32> = node!(0);
        let feed: SourceHandle<u32> = input.clone();
        let own: Arc<Mutex<Vec<DerivedHandle<u32>>>> = Arc::default();
        let found: Arc<Mutex<Vec<(u32, u32, u32)>>> = Arc::default();
        let (parts, starts) = (own.clone(), found.clone());
        let host = node!(|input| (first: u32 { init: 0 }, then: u32 { init: 0 }) {
            let value: u32 = *input.get();
            if let [first, then] = parts.lock().unwrap().as_slice() {
                starts.lock().unwrap().push((value, *first.get(), *then.get()));
            }
            // The run at 1 is superseded; the one at 2 takes over from it, and finds 3 waiting.
            if value == 1 || (value == 2 && *early) {
                write_from_outside(feed, value + 1);
            }
            emit { first: value };
            if value == 2 && !*early {
                write_from_outside(feed, value + 1);
            }
            emit { then: value };
            value
        });
        lithia::flush().await;
        *own.lock().unwrap() = vec![host.first.clone(), host.then.clone()];
        input.set(1);
        lithia_test::until(|| *input.get() == 3).await;
        lithia::testing::settled(&host.first).await;
        assert_eq!(*found.lock().unwrap(), vec![(1, 0, 0), (2, 0, 0), (3, 2, 2)], "early: {early}");
        assert_eq!((*host.first.get(), *host.then.get(), *host.node.get()), (3, 3, 3));
        own.lock().unwrap().clear();
    }
}

/// Reads `node`'s state from the runtime `beside` before `node`'s first run, runs `node`, and checks that the reader
/// ends on `Ready`.
async fn its_reader_ends_ready(node: DerivedHandle<u32>, beside: &tokio::runtime::Runtime) {
    let (sent, states): (std::sync::mpsc::Sender<State>, std::sync::mpsc::Receiver<State>) = std::sync::mpsc::channel();
    let reader: DerivedHandle<()> = std::thread::scope(|threads: &std::thread::Scope<'_, '_>| {
        threads
            .spawn(|| {
                let _entered: tokio::runtime::EnterGuard<'_> = beside.enter();
                node!(|node.node.state() as state| sent.send(*state.get()).unwrap())
            })
            .join()
            .unwrap()
    });
    assert_eq!(states.recv().unwrap(), State::Pending, "read before the node's first run");
    lithia::flush().await;
    lithia::testing::settled(&node).await;
    lithia::testing::settled(&reader).await;
    assert_eq!(*node.node.state().get(), State::Ready);
    assert_eq!(states.try_iter().last(), Some(State::Ready), "the reader saw the node `Ready`");
}

/// The runtime whose thread runs the test, and another, where a reader runs while the test's nodes wait for the first.
fn two_runtimes() -> (tokio::runtime::Runtime, tokio::runtime::Runtime) {
    (
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap(),
        tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap(),
    )
}

/// A run superseded in its first poll, whose item ended the node's `Pending`: a reader that saw the node `Pending` runs
/// again though neither run changed a value (spec §7.3 item 4, §7.6).
#[test]
fn a_reader_of_a_state_sees_ready_though_the_run_whose_item_ended_pending_was_superseded() {
    let (main, beside): (tokio::runtime::Runtime, tokio::runtime::Runtime) = two_runtimes();
    main.block_on(lithia::task::scope(async {
        let input: SourceHandle<u32> = node!(0);
        let feed: SourceHandle<u32> = input.clone();
        let host = node!(|input| (out: u32 { init: 0 }) {
            // Not emitted by every run, so equal to its `init`: an item, which ends `Pending` and changes no value.
            if *input.get() < 2 {
                emit { out: 0 };
            }
            if *input.get() == 0 {
                write_from_outside(feed, 1);
            }
            0u32
        });
        its_reader_ends_ready(host.node.handle().clone(), &beside).await;
    }));
}

/// The same run suspending after its item: the poll stabilizes the `Ready` it leaves, and the run that takes over
/// releases that change (spec §7.3 item 4, §7.6).
#[test]
fn a_reader_of_a_state_sees_ready_though_the_run_that_stabilized_it_was_superseded_as_it_suspended() {
    let (main, beside): (tokio::runtime::Runtime, tokio::runtime::Runtime) = two_runtimes();
    main.block_on(lithia::task::scope(async {
        let input: SourceHandle<u32> = node!(0);
        let feed: SourceHandle<u32> = input.clone();
        let host = node!(async |input| (out: u32 { init: 0 }) {
            emit { out: 0 };
            if *input.get() == 0 {
                write_from_outside(feed, 1);
                std::future::pending::<()>().await;
            }
            0u32
        });
        its_reader_ends_ready(host.node.handle().clone(), &beside).await;
    }));
}

/// A run superseded in its first poll before it published anything shows nothing though it suspends: a `Ready` node stays
/// `Ready`, and a `Failed` one `Failed`, until the run that takes over decides, which here never suspends (spec §7.3
/// item 4, §7.6).
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_run_superseded_as_it_first_suspends_shows_no_reader_its_pending() {
    for (first, before) in [(1, State::Ready), (0, State::Failed)] {
        let input: SourceHandle<u32> = node!(first);
        let feed: SourceHandle<u32> = input.clone();
        let slow: DerivedHandle<u32> = node!(async |input| {
            assert!(*input.get() != 0, "failed on purpose");
            if *input.get() == 2 {
                write_from_outside(feed, 3);
                std::future::pending::<()>().await;
            }
            *input.get()
        });
        lithia::testing::settled(&slow).await;
        let seen: Arc<Mutex<Vec<(State, bool)>>> = Arc::default();
        let reader: DerivedHandle<()> = node!(|slow.node.state() as state, slow.node.error() as error| {
            seen.lock().unwrap().push((*state.get(), error.get().is_some()));
        });
        lithia::testing::settled(&reader).await;
        input.set(2);
        lithia_test::until(|| *slow.get() == 3).await;
        lithia::testing::settled(&slow).await;
        lithia::testing::settled(&reader).await;
        let mut expected: Vec<(State, bool)> = vec![(before, before == State::Failed), (State::Ready, false)];
        expected.dedup();
        assert_eq!(*seen.lock().unwrap(), expected, "from {before:?}");
    }
}

/// A reader's run in flight that read an emit owes the propagation window the host-node's run releases later, so a join
/// of that reader and another output waits for it (spec §7.2, §7.6).
#[test]
fn a_join_waits_for_a_run_in_flight_that_read_an_emit_before_its_poll_ended() {
    let main: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let beside: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    let (reading, read): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let (go_on, may_go_on): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let read: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(read));
    let may_go_on: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(may_go_on));
    main.block_on(lithia::task::scope(async {
        let input: SourceHandle<u32> = node!(0);
        let kick: SourceHandle<u32> = node!(0);
        let kicked: SourceHandle<u32> = kick.clone();
        let host = node!(|input| (first: u32 { init: 0 }, then: u32 { init: 0 }) {
            let value: u32 = *input.get();
            emit { first: value };
            if value == 1 {
                write_from_outside(kicked, 1); // starts a run of `slow`, which reads this run's first emit
                read.lock().unwrap().recv().unwrap();
            }
            emit { then: value };
        });
        let slow: DerivedHandle<u32> = {
            let _entered: tokio::runtime::EnterGuard<'_> = beside.enter();
            node!(|host.first, kick| {
                let value: u32 = *host.first.get();
                if *kick.get() == 1 && value == 1 {
                    reading.send(()).unwrap();
                    may_go_on.lock().unwrap().recv().unwrap();
                }
                value
            })
        };
        let pairs: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
        let joined: Arc<Mutex<Vec<(u32, u32)>>> = pairs.clone();
        let join: DerivedHandle<()> =
            node!(|slow, host.then| joined.lock().unwrap().push((*slow.get(), *host.then.get())));
        let passed: Arc<AtomicU32> = Arc::default();
        let passing: Arc<AtomicU32> = passed.clone();
        // Nodes in a row below the output alone: the last runs after a join that did not wait would have.
        let one: DerivedHandle<u32> = node!(|host.then| *host.then.get());
        let two: DerivedHandle<u32> = node!(|one| *one.get());
        let _three: DerivedHandle<()> = node!(|two| passing.store(*two.get(), Ordering::SeqCst));
        lithia::flush().await;
        lithia::testing::settled(&join).await;
        input.set(1);
        lithia_test::until(|| count(&passed) == 1).await;
        let waited: Vec<(u32, u32)> = pairs.lock().unwrap().clone();
        go_on.send(()).unwrap();
        lithia::flush().await;
        assert_eq!(waited, vec![(0, 0)], "the join ran on the reader's old value");
        assert_eq!(*pairs.lock().unwrap(), vec![(0, 0), (1, 1)], "and it ran before `flush` returned");
    }));
}

/// Creating a source host-node is allowed where reading is, inside `update`, `modify`, `equals` and `with` closures:
/// its emits land in outputs no other thread can reach yet (spec §6.1).
#[lithia::test]
async fn a_source_host_node_is_created_inside_closures_that_may_not_write() {
    fn made(value: u32) -> u32 {
        let host = node!((out) { emit { out: value + 1 } });
        *host.out.get()
    }
    let n: SourceHandle<u32> = node!(1, { equals: |old: &u32, new: &u32| made(*old) == made(*new) });
    n.update(|old: &u32| made(*old));
    assert_eq!(*n.get(), 2);
    n.modify(|value: &mut u32| *value = made(*value));
    assert_eq!(*n.get(), 3);
    assert_eq!(n.with(|value: &u32| made(*value)), 4);
}

/// The body of a source host-node's creation run may not emit inside an `update` closure either (spec §3.7 rule 3).
#[lithia::test]
async fn an_emit_of_a_creation_run_inside_an_update_closure_panics() {
    let n: SourceHandle<u32> = node!(1);
    let writes: SourceHandle<u32> = n.clone();
    let made: std::thread::Result<()> = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _host = node!((out: u32) {
            writes.update(|old: &u32| {
                emit { out: *old };
                *old + 1
            });
        });
    }));
    assert!(made.is_err());
    assert_eq!(*n.get(), 1, "the update did not land");
}

/// Each name of an emit is a write of its own, in the order written: a comparator that panics leaves what was written
/// before it (spec §3.7 rule 2, §6.4).
#[lithia::test]
async fn an_emit_whose_second_comparison_panics_has_written_the_first() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (
        first: u32 { init: 0 },
        then: u32 { init: 0, equals: |old: &u32, new: &u32| { assert!(*new != 2, "two"); old == new } }
    ) {
        emit { first: *n.get(), then: *n.get() };
    });
    lithia::flush().await;
    assert_eq!((*host.first.get(), *host.then.get()), (1, 1));
    n.set(2);
    lithia::testing::settled(&host).await;
    assert_eq!(*host.node.state().get(), State::Failed);
    assert_eq!((*host.first.get(), *host.then.get()), (2, 1), "the first output was written before");
}

/// What `run` panics with.
fn panics(run: impl FnOnce()) -> String {
    let panic: Box<dyn std::any::Any + Send> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).expect_err("it panics");
    *panic.downcast::<String>().expect("a formatted panic")
}

/// Whether `message` refuses an emit written in the body at `written` that ran `ran`.
fn refuses(message: &str, written: &lithia::Site, ran: &str) -> bool {
    message.starts_with(&format!("lithia: an `emit` written in the body at {written} ran {ran};"))
}

/// An emit a closure carries into another node's body is refused, naming both, whatever that body emits: neither an
/// output of the same index nor its own value takes it, and it is not lost where that body has no such output
/// (spec §3.6).
#[lithia::test]
async fn an_emit_carried_into_another_body_is_refused_and_changes_neither_node() {
    let refused: Arc<Mutex<Vec<(&str, String)>>> = Arc::default();
    let inners: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let sites: Arc<Mutex<Vec<lithia::Site>>> = Arc::default();
    let n: SourceHandle<u32> = node!(1);
    let outer = node!(|n| (first: u32, second: u32) {
        let own = |v: u32| emit { node: v };
        let first = |v: u32| emit { first: v };
        let second = |v: u32| emit { second: v };
        let seven: u32 = *n.get() + 6;
        let note = |what: &'static str, message: String| refused.lock().unwrap().push((what, message));
        let inner = node!((only: u32) {
            emit { only: 1, node: 2u32 };
            note("an output of the same index", panics(|| first(seven)));
            note("its own value", panics(|| own(seven)));
            note("an output it has not", panics(|| second(seven)));
        });
        inners.lock().unwrap().push((*inner.node.get(), *inner.only.get()));
        sites.lock().unwrap().push(*inner.node.site());
        // Called in the body they are written in, they write its node.
        own(3);
        first(4);
        second(5);
    });
    lithia::testing::settled(&outer).await;
    let inner: lithia::Site = sites.lock().unwrap()[0];
    let refused: Vec<(&str, String)> = std::mem::take(&mut *refused.lock().unwrap());
    assert_eq!(refused.len(), 3);
    for (what, message) in &refused {
        assert!(refuses(message, outer.node.site(), &format!("inside the body at {inner}")), "{what}: {message}");
    }
    assert_eq!(*inners.lock().unwrap(), [(2, 1)], "the inner node holds what its own body emitted");
    assert_eq!((*outer.node.get(), *outer.first.get(), *outer.second.get()), (3, 4, 5));
}

/// What a body leaves for others to call.
type Carried = Arc<Mutex<Option<Arc<dyn Fn(u32) + Send + Sync>>>>;

/// What calling what `carried` holds with `value` panics with.
fn panics_carried(carried: &Carried, value: u32) -> String {
    let emit_late: Arc<dyn Fn(u32) + Send + Sync> =
        carried.lock().unwrap().clone().expect("a body carried an emit out");
    panics(|| emit_late(value))
}

/// An emit called once its run is over is refused: by a later run of the node, by the body of a node that emits
/// nothing, by a task the body spawned and by code outside every body (spec §3.6).
#[lithia::test]
async fn an_emit_carried_out_of_its_run_is_refused_wherever_it_is_called() {
    let n: SourceHandle<u32> = node!(1);
    let carried: Carried = Arc::default();
    let refused: Arc<Mutex<Vec<String>>> = Arc::default();
    let spawned: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>> = Arc::default();
    let b: DerivedHandle<u32> = node!(|n| {
        if *n.get() == 1 {
            *carried.lock().unwrap() = Some(Arc::new(move |v: u32| emit { node: v }));
            *spawned.lock().unwrap() = Some(tokio::spawn(async move { emit { node: 40 } }));
        } else {
            refused.lock().unwrap().push(panics_carried(carried, 41));
        }
        emit { node: *n.get() };
    });
    lithia::testing::settled(&b).await;
    let task: tokio::task::JoinHandle<()> = spawned.lock().unwrap().take().expect("the first run spawned it");
    let panic: String = *task.await.expect_err("refused").into_panic().downcast::<String>().expect("a message");
    assert!(refuses(&panic, b.node.site(), "outside any body"), "{panic}");
    let message: String = panics_carried(&carried, 42);
    assert!(refuses(&message, b.node.site(), "outside any body"), "{message}");
    let calls: DerivedHandle<()> = node!(|n| {
        let _ = n.get();
        refused.lock().unwrap().push(panics_carried(carried, 43));
    });
    lithia::testing::settled(&calls).await;
    let message: String = refused.lock().unwrap().remove(0);
    assert!(refuses(&message, b.node.site(), &format!("inside the body at {}", calls.node.site())), "{message}");
    lithia::dispose(&calls);
    n.set(2);
    lithia::testing::settled(&b).await;
    let message: String = refused.lock().unwrap().remove(0);
    assert!(refuses(&message, b.node.site(), "in a later run of it"), "{message}");
    assert_eq!(*b.get(), 2);
}

/// Hands its tokens on, as they are and as an expression.
macro_rules! hands_on {
    ({ $($body:tt)* }) => { $($body)* };
    ($value:expr) => { $value };
}

/// An emit in a macro's arguments, however deep, writes the node whose body it is written in, and so does one in the
/// body of a node made there: each finds the run its own body binds (spec §3.6).
#[lithia::test]
async fn an_emit_inside_macros_writes_the_node_of_the_body_it_is_written_in() {
    let n: SourceHandle<u32> = node!(1);
    let made: Arc<Mutex<Vec<u32>>> = Arc::default();
    let b = node!(|n| (selected: u32, traced: u32, handed: u32, asserted: u32) {
        let value: u32 = *n.get();
        tokio::select! {
            _ = std::future::ready(()) => emit { selected: value + 1 },
        }
        tracing::error!(target: "none", "{}", { emit { traced: value + 2 }; value });
        hands_on!({ hands_on!(emit { handed: value + 3 }); });
        assert!({
            let inner = node!((traced: u32) { hands_on!(emit { traced: value + 10 }); value + 11 });
            made.lock().unwrap().extend([*inner.traced.get(), *inner.node.get()]);
            emit { asserted: value + 4 };
            true
        });
        std::future::ready(()).await;
        hands_on!({ emit { node: value + 5 } });
    });
    lithia::testing::settled(&b).await;
    assert_eq!((*b.selected.get(), *b.handed.get(), *b.asserted.get(), *b.node.get()), (2, 4, 5, 6));
    assert_eq!(*made.lock().unwrap(), [11, 12]);
    let _ = b.traced.get(); // written only where a subscriber takes the event
}
