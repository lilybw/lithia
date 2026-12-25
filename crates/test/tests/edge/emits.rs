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

/// The outputs one emit names commit together or not at all: a comparator that panics leaves every one of them as it
/// was (spec §3.7 rule 2, §6.4).
#[lithia::test]
async fn an_emit_whose_second_comparison_panics_lands_none_of_its_outputs() {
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
    assert_eq!((*host.first.get(), *host.then.get()), (1, 1), "the first output did not land alone");
}
