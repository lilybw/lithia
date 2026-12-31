// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loads met by all that moves them: a value that arrives against a write from outside, a later load, a rerun, a failing
//! parent and a disposal, the start of a block that ran in the call which made its node, and the load that waits for
//! another (spec §3.6, §3.7 rules 4 and 5, §8, §9.2). A load moved by a keyed refresh is in `keyed`.

use super::*;
use lithia::StateReader;
use std::sync::Mutex as StdMutex;

/// A load that suspends once, then gives `value`.
async fn later(value: u32) -> u32 {
    SuspendOnce(false).await;
    value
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
        let arrives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| node.load(later(3)));
        arrives.join().unwrap();
        scope.settle(&node);
        assert_eq!((*node.get(), state(&node)), (3, State::Ready));
    });
}

/// The input changes as the load of the run before is first polled, which never gives a value: the load is dropped, its
/// future with it, and the next lands its own.
#[test]
fn a_rerun_drops_a_load_as_it_is_first_polled() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let dropped: std::sync::Arc<StdMutex<u32>> = Default::default();
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let (n, held): (u32, NotesDrop) = (*n.get(), NotesDrop(std::sync::Arc::clone(dropped)));
                emit { a: async move { let _held: NotesDrop = held; if n == 1 { std::future::pending::<()>().await; } n } };
            });
            (n, host.a.clone())
        });
        assert!(model::run_one(), "the first run");
        let polled: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        // The second run, or the load's poll where the worker took the run.
        let _: bool = model::run_one();
        polled.join().unwrap();
        scope.flush();
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (2, State::Ready));
        assert_eq!(*dropped.lock().unwrap(), 2, "a dropped load was left waiting");
    });
}

/// A load that took over from a dropped one lands on another thread as the next run hands its own over, which waits for
/// it: that one starts all the same, wherever it stood as the first landed.
#[test]
fn the_load_that_waits_starts_once_the_one_let_land_has_landed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move {
                    match n {
                        1 => std::future::pending().await,
                        2 => later(2).await,
                        _ => n,
                    }
                } };
            });
            (n, host.a.clone())
        });
        // The first run and its load, then the second, which drops that, and the first poll of its own load.
        while model::run_one() {}
        scope.batch(|| n.set(2));
        assert!(model::run_one(), "the second run");
        for _ in 0..2 {
            let _: bool = model::run_one();
        }
        let lands: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(3));
        let _: bool = model::run_one();
        lands.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (3, State::Ready));
    });
}

/// A load lands as the next run of its body starts, which goes on without emitting the output: that has its value, and
/// waits for nothing of the run's (spec §3.7 rule 5).
#[test]
fn a_load_that_lands_as_the_next_run_starts_leaves_its_output_ready() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, host) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(async |n| (a: u32) {
                if *n.get() == 1 {
                    emit { a: later(7) };
                } else {
                    std::future::pending::<()>().await;
                }
            });
            (n, host)
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let lands: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        // Whichever of the two the worker leaves.
        let _: bool = model::run_one();
        lands.join().unwrap();
        while model::run_one() {}
        assert_eq!((*host.a.get(), *host.a.node.state().get()), (7, State::Ready));
        // Its body waits for good.
        lithia::dispose(&host);
        scope.flush();
    });
}

/// A load for the node's own value lands as the next run of its body starts: the node is `Pending` for that run, which has
/// yet to give it a value (spec §3.4, §8).
#[test]
fn a_load_of_the_own_value_that_lands_as_the_next_run_starts_leaves_its_wait() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, node): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let node: DerivedHandle<u32> = node!(async |n| {
                if *n.get() == 1 {
                    emit { node: later(7) };
                } else {
                    std::future::pending::<()>().await;
                }
            });
            (n, node)
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let lands: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        let _: bool = model::run_one();
        lands.join().unwrap();
        while model::run_one() {}
        assert_eq!((*node.get(), *node.node.state().get()), (7, State::Pending));
        // Its body waits for good, and a model has no time to end it.
        lithia::dispose(&node);
    });
}

/// A load arrives as a parent fails its node, and with it the output: it lands, and the output stays failed (spec §9.2).
#[test]
fn a_load_that_arrives_as_a_parent_fails_its_node_lands_and_leaves_it_failed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (parent, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let parent: SourceHandle<u32> = node!(1);
            let host = node!(|parent| (a: u32 { resilience: NONE }) { emit { a: later(*parent.get()) } }, { resilience: NONE });
            (parent, host.a.clone())
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        // Its failure is delivered on this thread, as the other lands the output's load.
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| parent.load(async { 100 / std::hint::black_box(0u32) }));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!((*a.node.state().get(), *a.get()), (State::Failed, 1));
    });
}

/// A load fails as a parent fails its node: whichever comes first, that run gave the output no value, so the node runs
/// again once the parent recovers unchanged (spec §9.2).
#[test]
fn a_load_that_fails_as_a_parent_fails_its_node_is_loaded_again_on_recovery() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: std::sync::Arc<StdMutex<u32>> = std::sync::Arc::default();
        let (parent, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let parent: SourceHandle<u32> = node!(1);
            let host = node!(|parent| (a: u32 { resilience: NONE }) {
                *runs.lock().unwrap() += 1;
                let (parent, run): (u32, u32) = (*parent.get(), *runs.lock().unwrap());
                // The first run's load panics, and the next one's gives a value.
                emit { a: async move { later(parent).await / (run - 1) } };
            }, { resilience: NONE });
            (parent, host.a.clone())
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        // Its failure is delivered on this thread, as the output's load fails on the other.
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| parent.load(async { 100 / std::hint::black_box(0u32) }));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!(*a.node.state().get(), State::Failed);
        scope.batch(|| parent.set(1));
        while model::run_one() {}
        scope.flush();
        assert_eq!((*a.node.state().get(), *a.get()), (State::Ready, 1));
    });
}

/// As above, of a load for the node's own value; an output that fails with the node has the error the node ends with.
#[test]
fn a_load_of_the_own_value_that_fails_as_a_parent_fails_its_node_is_loaded_again_on_recovery() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: std::sync::Arc<StdMutex<u32>> = std::sync::Arc::default();
        let parent: SourceHandle<u32> = node!(1);
        let host = scope.batch(|| {
            node!(|parent| (beside: u32 { resilience: NONE }) {
                *runs.lock().unwrap() += 1;
                let (parent, run): (u32, u32) = (*parent.get(), *runs.lock().unwrap());
                emit { node: async move { later(parent).await / (run - 1) } };
            }, { resilience: NONE })
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| parent.load(async { 100 / std::hint::black_box(0u32) }));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!([*host.node.state().get(), *host.beside.node.state().get()], [State::Failed; 2]);
        let message = |error: &Option<std::sync::Arc<lithia::Failure>>| -> Option<String> {
            error.as_ref().map(|failure: &std::sync::Arc<lithia::Failure>| failure.message.clone())
        };
        assert_eq!(message(&host.beside.node.error().get()), message(&host.node.error().get()));
        scope.batch(|| parent.set(1));
        while model::run_one() {}
        scope.flush();
        assert_eq!((*host.node.state().get(), *host.node.get()), (State::Ready, 1));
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
/// starts and its loads are first polled: its own future drops, polled or not, and the output's with the output.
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
            assert_eq!(*dropped.lock().unwrap(), 1, "a disposed node's load was left waiting, or an output's dropped");
            scope.batch(|| lithia::dispose(&host.a));
            while model::run_one() {}
            assert_eq!(*dropped.lock().unwrap(), 2, "a disposed output's load was left waiting");
        });
    }
}

/// A node, or its output alone, is disposed as its body hands a load over: the load is refused, or dropped with the
/// ghost, which awaits nothing. Derived, so no block is held in place meanwhile.
#[test]
fn a_disposed_node_or_output_awaits_no_load_its_body_hands_over_meanwhile() {
    for output_alone in [false, true] {
        check(move || hand_a_load_to_a_ghost(output_alone));
    }
}

fn hand_a_load_to_a_ghost(output_alone: bool) {
    let scope: ModelScope = ModelScope::new();
    let (_n, host) = scope.batch(|| {
        let n: SourceHandle<u32> = node!(1);
        let host = node!(async |n| (a: u32) {
            let _ = n.get();
            SuspendOnce(false).await;
            emit { a: std::future::pending() };
        });
        (n, host)
    });
    assert!(model::run_one(), "the body's first poll");
    let hands: loom::thread::JoinHandle<()> = worker(1);
    scope.batch(|| {
        if output_alone {
            lithia::dispose(&host.a);
        } else {
            lithia::dispose(&host);
        }
    });
    hands.join().unwrap();
    while model::run_one() {}
    scope.flush();
    if output_alone {
        assert!(model::quiet(&host.a), "a ghost awaits a load");
    } else {
        // Handed over before the disposal, it is the output's own, which goes on.
        assert_eq!(*host.a.node.state().get(), State::Pending);
        scope.batch(|| lithia::dispose(&host.a));
        scope.flush();
        assert!(model::quiet(&host.a), "a ghost awaits a load");
    }
}

/// The same for a load brought from outside, which finds the node disposed or is dropped with it.
#[test]
fn a_disposed_node_awaits_no_load_brought_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let node: SourceHandle<u32> = scope.batch(|| node!(1u32));
        let loaded: SourceHandle<u32> = node.clone();
        let brings: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            ModelScope::new().batch(|| {
                let _: Result<(), lithia::DisposedError> = loaded.try_load(std::future::pending());
            });
        });
        scope.batch(|| lithia::dispose(&node));
        brings.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert!(model::quiet(&node), "a ghost awaits a load");
    });
}

/// A block that ran in the call handed its node's own value over; a write comes as its run starts, or its load arrives:
/// the write stands, and what the block handed its output lands all the same (spec §3.7 rule 5).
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
        assert_eq!((*host.a.get(), state(&host.a)), (8, State::Ready));
    });
}

/// The code of an output's load hands the node its own value over as the body ends without one: the node awaits it, which
/// the run's end is none of (spec §3.7 rule 5).
#[test]
fn a_run_that_ends_leaves_the_own_value_a_loads_code_hands_over_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_n, host) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(async |n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move {
                    emit { node: later(7) };
                    n
                } };
                SuspendOnce(false).await;
            }, { init: 0 });
            (n, host)
        });
        assert!(model::run_one(), "the body's first poll");
        let other: loom::thread::JoinHandle<()> = worker(1);
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        assert_eq!((*host.node.get(), *host.node.state().get()), (7, State::Ready), "the run's end dropped the load");
        assert_eq!((*host.a.get(), *host.a.node.state().get()), (1, State::Ready));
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

/// A block's run gives the load the block handed over its task as a load from outside takes that one's place: no step
/// waits for itself, and the later load lands.
#[test]
fn a_load_from_outside_stands_over_one_that_is_given_its_task_meanwhile() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let a: SourceHandle<u32> = scope.batch(|| node!((a: u32) { emit { a: later(7) } }).a.clone());
        let starts: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| a.load(later(5)));
        starts.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), state(&a)), (5, State::Ready));
    });
}

/// The next run hands its load over as the first one's emits an item, and goes on: whichever comes first, the first makes
/// way and the last run's value lands.
#[test]
fn a_load_that_emitted_makes_way_for_the_next_runs() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move {
                    if n == 3 { return n; }
                    SuspendOnce(false).await;
                    emit { a: n };
                    std::future::pending().await
                } };
            });
            (n, host.a.clone())
        });
        // The second run's load takes over from the first's, so it is let land.
        while model::run_one() {}
        scope.batch(|| n.set(2));
        assert!(model::run_one() && model::run_one(), "the second run, and its load's first poll");
        let emits: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(3));
        let _: bool = model::run_one();
        emits.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (3, State::Ready));
    });
}

/// A load is written over from outside as it is first polled, for which its node's reader waits in the run's window: the
/// reader sees the write last, and the window ends whichever comes first (spec §7.3 item 2).
#[test]
fn a_write_over_a_load_as_it_is_first_polled_lets_go_of_its_readers() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: std::sync::Arc<StdMutex<Vec<u32>>> = Default::default();
        let (a, _reader): (SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let host = node!((a: u32) { emit { a: async { 7 } } });
            let reader: DerivedHandle<()> = node!(|host.a as a| seen.lock().unwrap().push(*a.get()));
            (host.a.clone(), reader)
        });
        assert!(model::run_one(), "the block's run");
        let polls: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| a.set(5));
        polls.join().unwrap();
        scope.flush();
        assert_eq!((*a.get(), state(&a)), (5, State::Ready));
        assert_eq!(seen.lock().unwrap().last(), Some(&5));
    });
}

/// A run's two loads, there at once, are first polled by two workers: their node's reader waits for both, and runs once.
#[test]
fn the_readers_of_two_loads_there_at_once_wait_for_both() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: std::sync::Arc<StdMutex<Vec<(u32, u32)>>> = Default::default();
        let _held = scope.batch(|| {
            let host = node!((a: u32, b: u32) { emit { a: async { 7 }, b: async { 8 } } });
            let reader: DerivedHandle<()> =
                node!(|host.a as a, host.b as b| seen.lock().unwrap().push((*a.get(), *b.get())));
            (host, reader)
        });
        assert!(model::run_one(), "the block's run");
        let polls: loom::thread::JoinHandle<()> = worker(1);
        let _: bool = model::run_one();
        polls.join().unwrap();
        scope.flush();
        assert_eq!(*seen.lock().unwrap(), [(7, 8)]);
    });
}

/// The code of an output's load hands the next one over as a parent fails the node: the value it ends with, the latest,
/// lands, and the output fails with its node (spec §3.6, §9.2).
#[test]
fn a_load_whose_code_hands_the_next_over_as_a_parent_fails_its_node_goes_on() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (parent, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let parent: SourceHandle<u32> = node!(1);
            let host = node!(|parent| (a: u32 { resilience: NONE }) {
                let p: u32 = *parent.get();
                emit { a: async move {
                    SuspendOnce(false).await;
                    emit { a: later(p + 6) };
                    p + 5
                } };
            }, { resilience: NONE });
            (parent, host.a.clone())
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| parent.load(async { 100 / std::hint::black_box(0u32) }));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!((*a.node.state().get(), *a.get(), *parent.node.state().get()), (State::Failed, 6, State::Failed));
    });
}

/// The code of an output's load hands the next one over as a later run ends or fails, which emits nothing: the output is
/// not the body's, so the next lands (spec §3.6, §3.7 rule 5).
#[test]
fn a_load_whose_code_hands_the_next_over_as_a_later_run_ends_or_fails_goes_on() {
    for fails in [false, true] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let (n, host) = scope.batch(|| {
                let n: SourceHandle<u32> = node!(1);
                let host = node!(|n| (a: u32) {
                    let n: u32 = *n.get();
                    if n == 1 {
                        emit { a: async move {
                            SuspendOnce(false).await;
                            emit { a: later(7) };
                            std::future::pending().await
                        } };
                    } else if *fails {
                        let _: u32 = 100 / std::hint::black_box(0u32);
                    }
                });
                (n, host)
            });
            assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
            let other: loom::thread::JoinHandle<()> = worker(1);
            scope.batch(|| n.set(2));
            let _: bool = model::run_one();
            other.join().unwrap();
            while model::run_one() {}
            assert_eq!((*host.a.get(), *host.a.node.state().get()), (7, State::Ready));
            assert_eq!(*host.node.state().get() == State::Failed, fails);
            // Its first load waits for good.
            lithia::dispose(&host);
        });
    }
}

/// The code of a load of the node's own value hands the next one over as a later run ends without that value, which drops
/// the load: the node waits for nothing (spec §3.6, §3.7 rule 5).
#[test]
fn a_load_whose_code_hands_the_next_over_as_a_later_run_ends_without_the_own_value_hands_over_nothing() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, host) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (_beside: u32) {
                if *n.get() == 1 {
                    emit { node: async move {
                        SuspendOnce(false).await;
                        emit { node: std::future::pending::<u32>() };
                        7
                    } };
                }
            }, { init: 0 });
            (n, host)
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        assert_eq!(*host.node.state().get(), State::Ready);
    });
}

/// The code of an output's load gives the node its own value as the next run starts: that run's value stands, for only
/// the last run's loads may write anything but their own output (spec §3.7 rule 5).
#[test]
fn a_load_gives_the_own_value_as_the_next_run_starts() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, host) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                if n == 1 {
                    emit { a: async move {
                        SuspendOnce(false).await;
                        emit { node: 10 };
                        7
                    } };
                }
                n
            });
            (n, host)
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let gives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        let _: bool = model::run_one();
        gives.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!((*host.node.get(), *host.node.state().get()), (2, State::Ready));
        assert_eq!((*host.a.get(), *host.a.node.state().get()), (7, State::Ready), "its own output's load goes on");
    });
}

/// The code of an output's load gives the node its own value as the next run starts, which has yet to give it one: the
/// node is `Pending` for that run, whether the value came before it or no more (spec §3.4, §8).
#[test]
fn a_load_that_gives_the_own_value_as_the_next_run_starts_leaves_its_wait() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, host) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(async |n| (a: u32) {
                if *n.get() == 1 {
                    emit { a: async move {
                        SuspendOnce(false).await;
                        emit { node: 10 };
                        7
                    } };
                } else {
                    std::future::pending::<()>().await;
                }
            }, { init: 0 });
            (n, host)
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let gives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(2));
        let _: bool = model::run_one();
        gives.join().unwrap();
        while model::run_one() {}
        assert_eq!(*host.node.state().get(), State::Pending);
        assert_eq!((*host.a.get(), *host.a.node.state().get()), (7, State::Ready), "its own output's load goes on");
        // Its body waits for good, and a model has no time to end it.
        lithia::dispose(&host);
    });
}

/// The code of an output's load gives the node its own value as a parent fails the node: the value lands, the node stays
/// failed, and the load goes on for its output (spec §3.6, §9.2).
#[test]
fn a_load_gives_the_own_value_as_a_parent_fails_its_node() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let parent: SourceHandle<u32> = node!(1);
        let host = scope.batch(|| {
            node!(|parent| (a: u32) {
                let _ = parent.get();
                emit { a: async move {
                    SuspendOnce(false).await;
                    emit { node: 10 };
                    7
                } };
            }, { resilience: NONE, init: 0 })
        });
        assert!(model::run_one() && model::run_one(), "the first run, and its load's first poll");
        let gives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| parent.load(async { 100 / std::hint::black_box(0u32) }));
        let _: bool = model::run_one();
        gives.join().unwrap();
        while model::run_one() {}
        scope.flush();
        let states: [State; 2] = [*host.node.state().get(), *host.a.node.state().get()];
        assert_eq!((states, *host.node.get(), *host.a.get()), ([State::Failed, State::Ready], 10, 7));
    });
}

/// The code of an output's load gives the node its own value as a write from outside drops that load: nothing of it lands
/// after the write (spec §3.6, §3.7 rule 5).
#[test]
fn a_load_gives_the_own_value_as_a_write_drops_it() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let host = scope.batch(|| {
            node!((a: u32) {
                emit { a: async move {
                    SuspendOnce(false).await;
                    emit { node: 10 };
                    std::future::pending().await
                } };
                1u32
            })
        });
        assert!(model::run_one() && model::run_one(), "the block's run, and its load's first poll");
        let gives: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| host.a.set(5));
        let at_the_write: u32 = *host.node.get();
        gives.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!((*host.a.get(), state(&host.a)), (5, State::Ready));
        assert_eq!(*host.node.get(), at_the_write, "a dropped load wrote");
    });
}

/// The runtime shuts down as a load lands: its output has the value, or fails by itself, and waits for nothing that will
/// never come (spec §11.3).
#[test]
fn a_runtime_shuts_down_as_a_load_lands() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let host = scope.batch(|| node!((a: u32) { emit { a: later(7) } }));
        assert!(model::run_one() && model::run_one(), "the block's run, and its load's first poll");
        let lands: loom::thread::JoinHandle<()> = worker(1);
        model::shut_down();
        lands.join().unwrap();
        scope.flush();
        let failure: Option<std::sync::Arc<lithia::Failure>> = (*host.a.node.error().get()).clone();
        match state(&host.a) {
            State::Ready => assert_eq!((*host.a.get(), failure.is_none()), (7, true)),
            State::Failed => assert_eq!(failure.expect("a failure").message, "runtime shut down"),
            shown => panic!("the output is {shown:?} for a load that is gone"),
        }
        assert_eq!(*host.node.state().get(), State::Ready, "the block had ended");
    });
}

/// A load that took over lands on another thread, with the next run's, there at once, waiting for it: the window it
/// lands in stays open until that one was polled, so the reader runs once, on the newer value (spec §7.3 item 2).
#[test]
fn a_load_that_waited_is_first_polled_in_the_window_the_one_before_it_lands_in() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let seen: std::sync::Arc<StdMutex<Vec<u32>>> = Default::default();
        let (n, a, _reader): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                let gate: Gate = gate.clone();
                emit { a: async move {
                    if n < 3 { gate.passed().await }
                    n
                } };
            });
            let reader: DerivedHandle<()> = node!(|host.a as a| seen.lock().unwrap().push(*a.get()));
            (n, host.a.clone(), reader)
        });
        // The second run's load takes over from the first's; the third's waits for it, and holds no window open.
        for value in 2..=3u32 {
            scope.flush();
            scope.batch(|| n.set(value));
        }
        scope.flush();
        seen.lock().unwrap().clear();
        let lands: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        while seen.lock().unwrap().is_empty() {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        lands.join().unwrap();
        assert_eq!(*seen.lock().unwrap(), [3], "the reader waits for the load that waited");
        scope.flush();
        assert_eq!((*a.get(), *a.node.state().get()), (3, State::Ready));
        assert_eq!(*seen.lock().unwrap(), [3]);
    });
}

/// A write of another scope comes as a run starts, which takes it in, and hands over a load that is there at once: the
/// write's propagation window waits for the load's first poll as for the run, so its flush sees the value (spec §7.2).
#[test]
fn a_write_a_run_took_in_waits_for_the_first_poll_of_its_load() {
    check(|| {
        let (scope, other): (ModelScope, ModelScope) = (ModelScope::new(), ModelScope::new());
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move { n } };
            });
            (n, host.a.clone())
        });
        let reads: DerivedHandle<u32> = scope.batch(|| node!(|a| *a.get()));
        scope.flush();
        scope.batch(|| n.set(2));
        let polls: loom::thread::JoinHandle<()> = worker(2);
        other.batch(|| n.set(3));
        while !other.settled() {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!((*a.get(), *a.node.state().get(), *reads.get()), (3, State::Ready, 3));
        polls.join().unwrap();
        scope.settle(&reads);
    });
}

/// A run hands over a load that takes over from the first run's, and panics as a write supersedes it: whether that
/// fails the node or is nobody's, the next run's load lands (spec §3.7 rule 5, §9.1).
#[test]
fn a_run_that_panics_as_it_is_superseded_leaves_no_output_waiting_for_good() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move {
                    if n == 1 { std::future::pending::<()>().await }
                    later(n).await
                } };
                assert!(n != 2, "panics on purpose");
            });
            (n, host.a.clone())
        });
        scope.flush();
        scope.batch(|| n.set(2));
        let panics: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| n.set(3));
        panics.join().unwrap();
        scope.settle(&a);
        assert_eq!((*a.get(), *a.node.state().get()), (3, State::Ready));
    });
}

/// Runs what is due, here or on another thread, until `settled`.
fn run_until(settled: impl Fn() -> bool) {
    while !settled() {
        if !model::run_one() {
            loom::thread::yield_now();
        }
    }
}

/// Another scope writes as a load, there at once, is first polled on another thread: whether that is dropped before or
/// lands, its scope settles with a value as new as its own write (spec §3.6, §7.2).
#[test]
fn a_load_dropped_before_its_first_poll_leaves_its_windows_to_the_one_in_its_place() {
    check(|| {
        let (scope, other): (ModelScope, ModelScope) = (ModelScope::new(), ModelScope::new());
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move { n } };
            });
            (n, host.a.clone())
        });
        scope.flush();
        scope.batch(|| n.set(2));
        let polls: loom::thread::JoinHandle<()> = worker(2);
        other.batch(|| n.set(3));
        run_until(|| scope.settled());
        assert!(*a.get() >= 2, "the write of 2 settled with {}", *a.get());
        polls.join().unwrap();
        scope.settle(&a);
    });
}

/// A load that took over is first polled on another thread as the next run's, there at once too, comes to wait for it:
/// that run's window waits for the first poll of both, so its flush sees the last value (spec §3.7, §7.3 item 4).
#[test]
fn a_load_that_waits_for_one_in_its_first_poll_holds_its_windows() {
    check(|| {
        let (scope, other): (ModelScope, ModelScope) = (ModelScope::new(), ModelScope::new());
        let (n, a): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (a: u32) {
                let n: u32 = *n.get();
                emit { a: async move {
                    if n == 1 { std::future::pending::<()>().await }
                    n
                } };
            });
            (n, host.a.clone())
        });
        scope.flush();
        scope.batch(|| n.set(2));
        assert!(model::run_one(), "the second run, whose load takes over from the first's");
        let polls: loom::thread::JoinHandle<()> = worker(1);
        other.batch(|| n.set(3));
        run_until(|| other.settled());
        assert_eq!((*a.get(), *a.node.state().get()), (3, State::Ready));
        polls.join().unwrap();
        scope.settle(&a);
    });
}

/// Two sources and the output of a node that reads both, given a load of `10 * n + p`, there at once, by each run.
fn a_node_of_two_with_a_load(scope: &ModelScope) -> (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) {
    let made: (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
        let (n, p): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
        let host = node!(|n, p| (a: u32) {
            let both: u32 = *n.get() * 10 + *p.get();
            emit { a: async move { both } };
        });
        (n, p, host.a.clone())
    });
    scope.flush();
    made
}

/// Has another scope write 3 to `n` and `p`, which the run `p` made due reads before they are delivered: their window
/// waits for the first poll of the load that run hands over, which is next to come, with the node's children counted.
fn waits_for_a_first_poll(scope: &ModelScope, other: &ModelScope, n: &SourceHandle<u32>, p: &SourceHandle<u32>) {
    scope.batch(|| p.set(2));
    other.batch(|| {
        n.set(3);
        p.set(3);
        assert!(model::run_one(), "the run that reads them");
    });
    assert!(!other.settled(), "the load was not polled yet");
}

/// A reader is made as another scope's writes, which a run took in, wait for the first poll of its load: it is framed
/// for them, so their scope settles with the reader on them (spec §7.2).
#[test]
fn a_reader_made_while_a_write_waits_for_a_first_poll_is_framed_for_it() {
    check(|| {
        let (scope, other): (ModelScope, ModelScope) = (ModelScope::new(), ModelScope::new());
        let (n, p, a): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = a_node_of_two_with_a_load(&scope);
        waits_for_a_first_poll(&scope, &other, &n, &p);
        let reads: DerivedHandle<u32> = scope.batch(|| node!(|a| *a.get()));
        run_until(|| other.settled());
        assert_eq!(*reads.get(), 33);
        scope.settle(&reads);
    });
}

/// A node is let go of, with its sources, as another scope's writes wait for the first poll of its load: their scope
/// settles all the same (spec §7.2, §10.1).
#[test]
fn a_node_let_go_of_while_a_write_waits_for_a_first_poll_settles_it() {
    check(|| {
        let (scope, other): (ModelScope, ModelScope) = (ModelScope::new(), ModelScope::new());
        let (n, p, a): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = a_node_of_two_with_a_load(&scope);
        waits_for_a_first_poll(&scope, &other, &n, &p);
        drop((n, p, a));
        while model::run_one() {}
        assert!(other.settled(), "nothing is left to wait for");
    });
}

/// A node is replaced, as its maker runs again, while another scope's writes wait for the first poll of its load: their
/// scope settles all the same (spec §7.2, §10.1).
#[test]
fn a_node_replaced_while_a_write_waits_for_a_first_poll_settles_it() {
    check(|| {
        let (scope, other, third): (ModelScope, ModelScope, ModelScope) =
            (ModelScope::new(), ModelScope::new(), ModelScope::new());
        let (n, p, again): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
            scope.batch(|| (node!(1), node!(1), node!(1)));
        let maker: DerivedHandle<()> = scope.batch(|| {
            node!(|again| {
                let _: lithia::Ref<u32> = again.get();
                let _ = node!(|n, p| (a: u32) {
                    let both: u32 = *n.get() * 10 + *p.get();
                    emit { a: async move { both } };
                });
            })
        });
        scope.flush();
        waits_for_a_first_poll(&scope, &other, &n, &p);
        third.batch(|| again.set(2));
        let works: loom::thread::JoinHandle<()> = worker(1);
        while model::run_one() {}
        works.join().unwrap();
        while model::run_one() {}
        assert!(other.settled() && third.settled(), "nothing is left to wait for");
        drop((n, p, again, maker));
    });
}

/// A node that is to be culled is written to beside the first poll of its load, for which another scope's writes wait: it
/// runs on that as well, every scope settles, and what looks at it afterwards has it run no more (spec §7.2, §10.1).
#[test]
fn a_node_to_be_culled_runs_on_a_write_beside_a_first_poll_and_ends() {
    check(|| {
        let (scope, other, third): (ModelScope, ModelScope, ModelScope) =
            (ModelScope::new(), ModelScope::new(), ModelScope::new());
        let runs: Arc<StdMutex<Vec<u32>>> = Arc::default();
        let (n, p, a): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let (n, p): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1).scoped());
            let runs: Arc<StdMutex<Vec<u32>>> = runs.clone();
            let host = node!(|n, p| (a: u32) {
                let both: u32 = *n.get() * 10 + *p.get();
                runs.lock().unwrap().push(both);
                emit { a: async move { both } };
            });
            (n, p, host.a.clone())
        });
        scope.flush();
        waits_for_a_first_poll(&scope, &other, &n, &p);
        let state: StateReader = a.node.state();
        drop((p, a)); // `p` is scoped, so the node ends once its work is over
        third.batch(|| n.set(4));
        let works: loom::thread::JoinHandle<()> = worker(1);
        works.join().unwrap();
        while model::run_one() {}
        assert!(other.settled() && third.settled() && scope.settled(), "nothing is left to wait for");
        let kept: StateReader = scope.batch(|| state.clone());
        scope.settle(&kept);
        assert_eq!((runs.lock().unwrap().clone(), *kept.get()), (vec![11, 33, 43], State::Ready));
        drop((kept, state, n));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}
