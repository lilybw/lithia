// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The first step of a future a body emitted, which its run takes once the body's poll has ended and before it delivers
//! what both did (spec §3.6, §7.3 item 2).

use std::future::ready;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use lithia::testing::settled;
use lithia::{DerivedHandle, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

use crate::gate::{Gate, Hold, gate};

/// What each run of a reader saw.
type Seen<T> = Arc<Mutex<Vec<T>>>;

/// Two values, and the states of their nodes.
type ValuesAndStates = (u32, u32, State, State);

/// Values that are there at once, those that the code of a load emits included, reach a child in one run, and neither
/// node shows `Pending` on the way.
#[lithia::test]
async fn values_there_at_once_reach_a_child_together() {
    let id: SourceHandle<u32> = node!(1);
    let side_by_side = node!(|id| (a: u32, b: u32) {
        let id: u32 = *id.get();
        emit { a: async move { id * 10 }, b: async move { id * 100 } };
    });
    let in_turn = node!(|id| (a: u32, b: u32) {
        let id: u32 = *id.get();
        emit { a: async move {
            emit { b: async move { id * 100 } };
            id * 10
        } };
    });
    let first: Seen<ValuesAndStates> = Arc::default();
    let second: Seen<ValuesAndStates> = Arc::default();
    let _first: DerivedHandle<()> = node!(|side_by_side.a as a, side_by_side.b as b,
        side_by_side.a.node.state() as of_a, side_by_side.b.node.state() as of_b| {
        first.lock().unwrap().push((*a.get(), *b.get(), *of_a.get(), *of_b.get()));
    });
    let _second: DerivedHandle<()> = node!(|in_turn.a as a, in_turn.b as b,
        in_turn.a.node.state() as of_a, in_turn.b.node.state() as of_b| {
        second.lock().unwrap().push((*a.get(), *b.get(), *of_a.get(), *of_b.get()));
    });
    settled(&id).await;
    id.set(2);
    settled(&id).await;
    let expected: [ValuesAndStates; 2] = [(10, 100, State::Ready, State::Ready), (20, 200, State::Ready, State::Ready)];
    assert_eq!(*first.lock().unwrap(), expected);
    assert_eq!(*second.lock().unwrap(), expected);
}

/// The first steps of one body's futures come one after another, on the thread of its run; what goes on after them does so
/// side by side, each in a task of its own.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn first_steps_come_one_after_another_and_what_follows_side_by_side() {
    let steps: Seen<(&'static str, ThreadId)> = Arc::default();
    let meeting: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(2));
    let host = node!((left: u32, right: u32) {
        let of_left: Seen<(&'static str, ThreadId)> = steps.clone();
        let of_right: Seen<(&'static str, ThreadId)> = steps.clone();
        let (left_meets, right_meets): (Arc<tokio::sync::Barrier>, Arc<tokio::sync::Barrier>) =
            (meeting.clone(), meeting.clone());
        emit {
            left: async move {
                for step in ["left begins", "left ends"] {
                    of_left.lock().unwrap().push((step, std::thread::current().id()));
                    std::thread::yield_now();
                }
                left_meets.wait().await;
                1
            },
            right: async move {
                for step in ["right begins", "right ends"] {
                    of_right.lock().unwrap().push((step, std::thread::current().id()));
                }
                right_meets.wait().await;
                2
            },
        };
    });
    settled(&host).await;
    assert_eq!((*host.left.get(), *host.right.get()), (1, 2));
    let (taken, threads): (Vec<&str>, Vec<ThreadId>) = steps.lock().unwrap().iter().copied().unzip();
    assert_eq!(taken, ["left begins", "left ends", "right begins", "right ends"]);
    assert!(threads.iter().all(|thread: &ThreadId| *thread == threads[0]), "one thread: {threads:?}");
}

/// A first step may wait for the scope's windows with `flush`, its run's among them: it goes on once they have settled.
#[lithia::test]
async fn a_first_step_that_flushes_goes_on_once_its_run_has_delivered() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (a: u32, b: u32) {
        let n: u32 = *n.get();
        emit { b: n, a: async move {
            lithia::flush().await;
            n
        } };
    });
    settled(&n).await;
    n.set(2);
    settled(&n).await;
    assert_eq!((*host.a.get(), *host.b.get(), *host.a.node.state().get()), (2, 2, State::Ready));
}

/// What a first step sets reaches a child together with what its run emitted.
#[lithia::test]
async fn what_a_first_step_sets_reaches_a_child_with_what_its_run_emitted() {
    let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
    let to_x: lithia::Setter<u32> = x.setter();
    let host = node!(|n| (a: u32, b: u32) {
        let (n, to_x): (u32, lithia::Setter<u32>) = (*n.get(), to_x.clone());
        emit { b: n, a: async move {
            to_x.set(n);
            n
        } };
    });
    let seen: Seen<(u32, u32, u32)> = Arc::default();
    let _reader: DerivedHandle<()> =
        node!(|host.a as a, host.b as b, x| seen.lock().unwrap().push((*a.get(), *b.get(), *x.get())));
    settled(&n).await;
    n.set(2);
    settled(&n).await;
    assert_eq!(*seen.lock().unwrap(), [(1, 1, 1), (2, 2, 2)]);
}

/// A first step that disposes of the node it is for drops its own load, and the loads of the outputs go on.
#[lithia::test]
async fn a_first_step_that_disposes_of_its_node_ends_with_it_and_leaves_the_outputs() {
    let n: SourceHandle<u32> = node!(1);
    let made: Arc<OnceLock<DerivedHandle<u32>>> = Arc::default();
    let itself: Arc<OnceLock<DerivedHandle<u32>>> = made.clone();
    let host = node!(|n| (before: u32, after: u32) {
        let (n, itself): (u32, Arc<OnceLock<DerivedHandle<u32>>>) = (*n.get(), itself.clone());
        emit {
            before: async move { n },
            node: async move {
                if n == 2 {
                    lithia::dispose(itself.get().expect("the node is made"));
                }
                n
            },
            after: async move {
                tokio::task::yield_now().await;
                n
            },
        };
    });
    settled(&n).await;
    assert!(made.set(host.node.handle().clone()).is_ok());
    n.set(2);
    until(|| (*host.before.get(), *host.after.get()) == (2, 2)).await;
    assert_eq!(*host.node.state().get(), State::Ghost);
}

/// A first step runs in its run's tokio context: it may spawn, and wait for what it spawned.
#[lithia::test]
async fn a_first_step_may_spawn_and_wait_for_the_task() {
    let n: SourceHandle<u32> = node!(1);
    let host: DerivedHandle<u32> = node!(|n| {
        let n: u32 = *n.get();
        emit { node: async move { tokio::spawn(async move { 10 * n }).await.unwrap() } };
    });
    settled(&n).await;
    n.set(2);
    settled(&n).await;
    assert_eq!((*host.get(), *host.node.state().get()), (20, State::Ready));
}

/// A load that waited for the one let land takes its first step in the poll that one lands in, so a child runs once, on the
/// last of the two values (spec §3.7).
#[lithia::test]
async fn a_load_that_waited_steps_in_the_poll_the_one_before_lands_in() {
    let n: SourceHandle<u32> = node!(1);
    let (gate, polls): (Arc<Notify>, Arc<AtomicU32>) = Default::default();
    let (opens, polled): (Arc<Notify>, Arc<AtomicU32>) = (gate.clone(), polls.clone());
    let host = node!(|n| (a: u32) {
        let (n, gate, polls): (u32, Arc<Notify>, Arc<AtomicU32>) = (*n.get(), gate.clone(), polls.clone());
        if n == 3 {
            emit { a: async move {
                polls.fetch_add(1, Ordering::SeqCst);
                ready(n).await
            } };
        } else {
            emit { a: async move {
                gate.notified().await;
                n
            } };
        }
    });
    let seen: Seen<u32> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|host.a as a| seen.lock().unwrap().push(*a.get()));
    for value in [2, 3] {
        lithia::flush().await;
        n.set(value);
    }
    lithia::flush().await;
    assert_eq!((polled.load(Ordering::SeqCst), *host.a.get()), (0, 0), "the third waits for the second");
    opens.notify_one();
    until(|| *host.a.get() == 3).await;
    settled(&n).await;
    assert_eq!((polled.load(Ordering::SeqCst), &seen.lock().unwrap()[..]), (1, &[0, 3][..]));
}

/// A load from outside whose first step is under way shows no `Pending` yet, though a newer block of its keyed node
/// suspends meanwhile (spec §4.7, §7.6).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_block_that_suspends_during_the_first_step_of_a_load_from_outside_shows_no_pending() {
    let n: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Option<SourceHandle<u32>>> = node!(|n| {
        let n: u32 = *n.get();
        // A block that emits is its node's body, and replaces a load from outside only once it gives a value.
        Some(node!(async { if *n == 1 { emit { node: 1 }; } std::future::pending::<()>().await; }, { key: 0u8 }))
    });
    lithia::flush().await;
    let kept: SourceHandle<u32> = maker.get().as_ref().clone().expect("the maker ran");
    until(|| *kept.get() == 1).await;
    let (held, first_step): (Hold, Gate) = gate();
    let begun: Arc<AtomicU32> = Arc::default();
    let (loaded, begins): (SourceHandle<u32>, Arc<AtomicU32>) = (kept.clone(), begun.clone());
    let loading: tokio::task::JoinHandle<()> = tokio::spawn(async move {
        loaded.load(async move {
            begins.store(1, Ordering::SeqCst);
            held.hold();
            5
        });
    });
    until(|| begun.load(Ordering::SeqCst) == 1).await;
    n.set(2);
    lithia::flush().await;
    assert_eq!((*kept.get(), *kept.node.state().get()), (1, State::Ready));
    first_step.open();
    loading.await.unwrap();
    assert_eq!((*kept.get(), *kept.node.state().get()), (5, State::Ready));
}
