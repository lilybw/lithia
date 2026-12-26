// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loads met by all that moves them: a value that arrives against a write from outside, a later load, a rerun and a
//! disposal, the start of a block that ran in the call which made its node, and the end of a run with its last load
//! (spec §3.6, §3.7 rules 4 and 5, §7.3 item 4). A load moved by a keyed refresh is in `keyed`.

use super::*;
use std::sync::Mutex as StdMutex;

/// A load that suspends once, then gives `value`.
async fn later(value: u32) -> u32 {
    SuspendOnce(false).await;
    value
}

/// Polls `polls` tasks on a thread of its own, as a worker does.
fn worker(polls: u32) -> loom::thread::JoinHandle<()> {
    loom::thread::spawn(move || {
        for _ in 0..polls {
            let _: bool = model::run_one();
        }
    })
}

fn state(node: &SourceHandle<u32>) -> State {
    *node.node.state().get()
}

/// A host-node's two outputs, each a load that has been polled once: the next poll of either gives its value.
fn two_loads(scope: &ModelScope) -> (SourceHandle<u32>, SourceHandle<u32>) {
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
        let host = node!((a: u32, b: u32) { emit { a: later(7), b: later(8) } });
        (host.a.clone(), host.b.clone())
    });
    assert!(model::run_one() && model::run_one() && model::run_one(), "the block's run, and a poll of each load");
    (a, b)
}

/// A value arrives as its output is written from outside: the write stands, whichever came first, and the other output's
/// load lands.
#[test]
fn a_write_stands_over_a_load_that_arrives_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = two_loads(&scope);
        let arrives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| a.set(5));
        arrives.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), state(&a), *b.get(), state(&b)), (5, State::Ready, 8, State::Ready));
    });
}

/// A value arrives as the body, polled on another thread, hands its output the next one over: the later load lands.
#[test]
fn a_later_emit_stands_over_a_load_that_arrives_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        // Derived, so no block is held in place as either lands.
        let (_n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(async |n| (a: u32) {
                emit { a: later(*n.get()) };
                SuspendOnce(false).await;
                emit { a: later(*n.get() + 1) };
            });
            (n, host.a.clone())
        });
        assert!(model::run_one() && model::run_one(), "the body's first poll and its load's, or the body's second");
        let other: loom::thread::JoinHandle<()> = worker(1);
        let _: bool = model::run_one();
        other.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (2, State::Ready));
    });
}

/// A value loaded from outside arrives as another thread loads the next: the later load lands.
#[test]
fn a_later_load_from_outside_stands_over_one_that_arrives_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let node: SourceHandle<u32> = scope.batch(|| node!(1u32));
        scope.batch(|| node.load(later(2)));
        assert!(model::run_one(), "the load's first poll");
        let arrives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| node.load(later(3)));
        arrives.join().unwrap();
        scope.settle(&node);
        assert_eq!((*node.get(), state(&node)), (3, State::Ready));
    });
}

/// The input changes as the load of the run before is first polled, which never gives a value: the load is dropped, the
/// run ends, and the next lands its own.
#[test]
fn a_rerun_drops_a_load_as_it_is_first_polled() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move { if n == 1 { std::future::pending::<()>().await; } n } };
            });
            (n, host.a.clone())
        });
        assert!(model::run_one(), "the first run");
        let polled: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        polled.join().unwrap();
        scope.flush();
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (2, State::Ready));
    });
}

/// Notes its drop, unseen by loom.
struct NotesDrop(std::sync::Arc<StdMutex<u32>>);

impl Drop for NotesDrop {
    fn drop(&mut self) {
        *self.0.lock().unwrap() += 1;
    }
}

/// A host-node whose block ran in the call, with a load for its own value and one for its output, is disposed as its run
/// starts and its loads are first polled: both futures drop, whether they were polled or not.
#[test]
fn a_disposal_drops_the_loads_of_a_block_as_its_run_starts() {
    for polled_before in [0, 1] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let dropped: std::sync::Arc<StdMutex<u32>> = Default::default();
            let host = scope.batch(|| {
                let never = |held: NotesDrop| async move {
                    let _held: NotesDrop = held;
                    std::future::pending::<u32>().await
                };
                let (own, out) = (never(NotesDrop(dropped.clone())), never(NotesDrop(dropped.clone())));
                node!((a: u32) { emit { node: own, a: out } })
            });
            for _ in 0..polled_before {
                assert!(model::run_one(), "the block's run");
            }
            let starts: loom::thread::JoinHandle<()> = worker(2);
            scope.batch(|| lithia::dispose(&host.node));
            starts.join().unwrap();
            scope.flush();
            assert_eq!(*dropped.lock().unwrap(), 2, "a disposed node's load was left waiting");
        });
    }
}

/// A block that ran in the call handed its node's own value over; a write comes as its run starts, or its load arrives:
/// the write stands, what the block handed its output goes with it or had landed, and nothing is left `Pending`.
#[test]
fn a_write_to_the_own_value_of_a_block_that_ran_stands_as_its_run_starts() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let host = scope.batch(|| node!((a: u32) { emit { node: async { 7u32 }, a: async { 8 } } }));
        let starts: loom::thread::JoinHandle<()> = worker(2);
        scope.batch(|| host.node.set(5));
        starts.join().unwrap();
        scope.settle(&host);
        assert_eq!((*host.node.get(), *host.node.state().get()), (5, State::Ready));
        assert!([0, 8].contains(&*host.a.get()));
        assert_eq!(state(&host.a), State::Ready, "nothing feeds the output any more");
    });
}

/// An output is loaded from outside as the run of its host-node ends without emitting it: it stays `Pending` for that
/// load, which the run's end is none of (spec §3.7 rule 5).
#[test]
fn a_run_that_ends_leaves_the_pending_of_an_output_loaded_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let a: SourceHandle<u32> = scope.batch(|| {
            let host = node!((a: u32, b: u32) async { emit { b: 1 } });
            host.a.clone()
        });
        let ends: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| a.load(std::future::pending()));
        ends.join().unwrap();
        scope.flush();
        assert_eq!(state(&a), State::Pending, "the run's end took the load's wait for its own");
        scope.batch(|| a.set(3));
        scope.settle(&a);
        assert_eq!((*a.get(), state(&a)), (3, State::Ready));
    });
}

/// The two loads of a run end at once, on two threads, as its input changes or not: the run ends with the last of them,
/// whichever that is, and the next one starts.
#[test]
fn a_run_ends_with_the_last_of_two_loads_that_end_at_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, a, b): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32, b: u32) {
                let n: u32 = *n.get();
                emit { a: async move { n }, b: async move { n * 10 } };
            });
            (n, host.a.clone(), host.b.clone())
        });
        assert!(model::run_one(), "the first run");
        let other: loom::thread::JoinHandle<()> = worker(1);
        let _: bool = model::run_one();
        other.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), *b.get()), (1, 10));
        scope.batch(|| n.set(2));
        scope.settle(&a);
        assert_eq!((*a.get(), *b.get()), (2, 20), "the run after it started");
    });
}

/// A body returns as its load lands on another thread: the run ends with whichever comes last.
#[test]
fn a_run_ends_though_its_body_and_its_last_load_end_at_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(async |n| (a: u32) {
                emit { a: later(*n.get()) };
                SuspendOnce(false).await;
            });
            (n, host.a.clone())
        });
        assert!(model::run_one() && model::run_one(), "a first poll of the body, then of either");
        let other: loom::thread::JoinHandle<()> = worker(1);
        let _: bool = model::run_one();
        other.join().unwrap();
        scope.settle(&a);
        scope.batch(|| n.set(2));
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (2, State::Ready));
    });
}

/// A synchronous host-node reruns while another propagation window settles it unchanged, which stabilizes it: a reader of
/// its output's state never sees the `Pending` the output passes through between the run's start and its emit (spec §7.6).
#[test]
fn a_reader_of_an_outputs_state_sees_no_passing_pending() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: std::sync::Arc<StdMutex<Vec<State>>> = Default::default();
        let (n, same, a, _reader): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) =
            scope.batch(|| {
                let n: SourceHandle<u32> = node!(1);
                let same: SourceHandle<u32> = node!(1);
                let unchanged: DerivedHandle<u32> = node!(|same| *same.get() / 10);
                let host = node!(|n, unchanged| (a: u32) {
                    emit { a: *n.get() + *unchanged.get() };
                });
                let reader: DerivedHandle<()> =
                    node!(|host.a.node.state() as state| seen.lock().unwrap().push(*state.get()));
                (n, same, host.a.clone(), reader)
            });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            let scope: ModelScope = ModelScope::new();
            scope.flush_batch(|| same.set(2));
        });
        scope.flush_batch(|| n.set(2));
        other.join().unwrap();
        scope.flush();
        assert_eq!((*a.get(), *a.node.state().get()), (2, State::Ready));
        assert_eq!(*seen.lock().unwrap(), [State::Ready], "a state the output only passed through");
    });
}
