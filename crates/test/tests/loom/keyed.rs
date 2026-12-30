// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed nodes reclaimed across a creator's runs (spec §10.1).

use super::*;
use lithia::__private::model::FlickerModel;
use lithia::Metadata as _;

/// The keyed form: the child waits until its creator's run has reclaimed it with new captures.
#[test]
fn a_creator_reclaims_its_keyed_child_before_it_runs() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let seen: std::sync::Arc<std::sync::Mutex<Vec<(u32, u32)>>> = Default::default();
            let input: SourceHandle<u32> = scope.batch(|| {
                let input: SourceHandle<u32> = node!(0);
                node!(|input| {
                    let label: u32 = *input.get();
                    node!(
                        |input| {
                            let pair: (u32, u32) = (*label, *input.get());
                            seen.lock().unwrap().push(pair);
                        },
                        { key: 0u8 },
                    );
                });
                input
            });
            scope.flush();
            scope.batch(|| input.set(1));
            scope.flush();
            let runs: Vec<(u32, u32)> = seen.lock().unwrap().clone();
            assert_eq!(runs, [(0, 0), (1, 1)]);
        });
    });
}

/// A keyed child is reclaimed by its creator's rerun on the worker while its last outside handle
/// drops on the main thread: the holdover keeps it, and with equal captures it does not run again.
#[test]
fn a_keyed_child_is_reclaimed_while_its_handle_drops() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (tick, k, runs, list): (
                SourceHandle<u32>,
                SourceHandle<u32>,
                SourceHandle<u32>,
                DerivedHandle<Option<DerivedHandle<u32>>>,
            ) = scope.batch(|| {
                let tick: SourceHandle<u32> = node!(0);
                let k: SourceHandle<u32> = node!(1);
                let runs: SourceHandle<u32> = node!(0);
                let list: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|tick| {
                    let _ = tick.get();
                    Some(node!(
                        |k| {
                            runs.update(|n: &u32| n + 1);
                            *k.get()
                        },
                        { key: 0u8 },
                    ))
                });
                (tick, k, runs, list)
            });
            scope.flush();
            let child: DerivedHandle<u32> = (*list.get()).clone().expect("child");
            scope.batch(|| tick.set(1));
            drop(child);
            scope.flush();
            assert_eq!(*runs.get(), 1);
            assert_eq!(scope.live(), 5);
            drop(k);
        });
    });
}

/// A creator is disposed while its rerun reclaims a keyed child: the child is let go with the
/// creator's holdover, whichever comes first.
#[test]
fn a_creator_is_disposed_while_its_run_reclaims() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (tick, k, creator): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
                let tick: SourceHandle<u32> = node!(0);
                let k: SourceHandle<u32> = node!(1);
                let creator: DerivedHandle<()> = node!(|tick| {
                    let _ = tick.get();
                    node!(
                        |k| {
                            let _ = k.get();
                        },
                        { key: 0u8 },
                    );
                });
                (tick, k, creator)
            });
            scope.flush();
            scope.batch(|| tick.set(1));
            lithia::dispose(&creator);
            scope.flush();
            // A disposed node's run no longer counts for `flush`, so a body still running on the
            // worker may hold a creation it has not dropped yet; a leak would spin here.
            while scope.live() > 2 {
                if !model::run_one() {
                    loom::thread::yield_now();
                }
            }
            drop(k);
        });
    });
}

/// A write supersedes a creator's run after it created a keyed child: the stopped run's keyed
/// nodes wait in the holdover, and the follow-up run reclaims the child instead of a new one.
#[test]
fn a_superseded_creator_hands_its_keyed_child_on() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let created: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
            let (id, k, runs, _loader): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) =
                scope.batch(|| {
                    let id: SourceHandle<u32> = node!(7);
                    let k: SourceHandle<u32> = node!(1);
                    let runs: SourceHandle<u32> = node!(0);
                    let loader: DerivedHandle<()> = node!(|id| {
                        let _ = id.get();
                        node!(
                            |k| {
                                let _ = k.get();
                                runs.update(|n: &u32| n + 1);
                            },
                            { key: 0u8 },
                        );
                        created.store(true, Ordering::SeqCst);
                        loom::thread::yield_now(); // the write may land here
                    });
                    (id, k, runs, loader)
                });
            wait_for(&created);
            scope.batch(|| id.set(8));
            scope.flush();
            assert_eq!(*runs.get(), 1);
            assert_eq!(scope.live(), 5);
            drop(k);
        });
    });
}

/// A creator is superseded by a write, or reruns after it, while the task of its keyed async source block is queued,
/// gated or under way: the block the last run brought runs once and delivers (spec §8; §10.1, Keyed nodes).
#[test]
fn a_refreshed_block_runs_once_and_delivers_whenever_it_starts() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            // A `std` one, which captures compare by pointer: with loom's, every creation would refresh the block.
            let started: std::sync::Arc<std::sync::Mutex<Vec<u32>>> = Default::default();
            let (version, creator): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = scope.batch(|| {
                let version: SourceHandle<u32> = node!(0);
                let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|version| {
                    let number: u32 = *version.get();
                    Some(node!(
                        async {
                            started.lock().unwrap().push(*number);
                            SuspendOnce(false).await;
                            emit { node: number * 10 };
                        },
                        { key: 0u8 },
                    ))
                });
                (version, creator)
            });
            scope.batch(|| version.set(1));
            scope.flush();
            let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
            scope.settle(&block);
            assert!(block.node.state().get() == State::Ready, "the new block ran to its end");
            assert_eq!(*block.get(), 10, "and its item landed");
            let started: Vec<u32> = started.lock().unwrap().clone();
            assert!(started == [1] || started == [0, 1], "each block at most once, the new one last: {started:?}");
        });
    });
}

/// A keyed async source refreshed again, maybe within the first new block's first poll: a block that saw itself
/// replaced before it suspended shows nothing to the readers of the node's state (spec §7.3 item 4, §7.6, §8).
#[test]
fn a_block_replaced_within_its_first_poll_shows_its_nodes_readers_nothing() {
    // Across executions, with std's atomic: whether any had a block see itself replaced before it suspended.
    let reached: std::sync::Arc<std::sync::atomic::AtomicBool> = Default::default();
    let reaches: std::sync::Arc<std::sync::atomic::AtomicBool> = reached.clone();
    check(move || {
        let reaches: std::sync::Arc<std::sync::atomic::AtomicBool> = reaches.clone();
        with_worker(move || {
            let scope: ModelScope = ModelScope::new();
            // Whether the last block has replaced the one before, and whether that one saw so before it suspended.
            let refreshed: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
            let replaced: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
            let (version, creator): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = scope.batch(|| {
                let version: SourceHandle<u32> = node!(0);
                let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|version| {
                    let number: u32 = *version.get();
                    let block: SourceHandle<u32> = node!(
                        async {
                            if *number == 1 {
                                replaced.store(refreshed.load(Ordering::SeqCst), Ordering::SeqCst);
                                SuspendOnce(false).await;
                            }
                            number * 10
                        },
                        { key: 0u8 },
                    );
                    if number == 2 {
                        refreshed.store(true, Ordering::SeqCst);
                    }
                    Some(block)
                });
                (version, creator)
            });
            scope.flush();
            let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
            scope.settle(&block);
            let seen: std::sync::Arc<std::sync::Mutex<Vec<State>>> = Default::default();
            let _reader: DerivedHandle<()> =
                scope.batch(|| node!(|block.node.state() as state| seen.lock().unwrap().push(*state.get())));
            scope.flush();
            scope.batch(|| version.set(1));
            scope.batch(|| version.set(2));
            scope.flush();
            scope.settle(&block);
            assert_eq!(*block.get(), 20, "the last block brought delivered");
            let seen: Vec<State> = seen.lock().unwrap().clone();
            if replaced.load(Ordering::SeqCst) {
                reaches.store(true, std::sync::atomic::Ordering::SeqCst);
                assert_eq!(seen, [State::Ready], "a replaced block showed something");
            }
            assert_eq!(seen.last(), Some(&State::Ready));
            // No run's `Pending` is left passing, which `held` refuses.
            assert_eq!(FlickerModel::of(&block).held().0, State::Ready);
        });
    });
    assert!(reached.load(std::sync::atomic::Ordering::SeqCst), "no execution had a block see itself replaced");
}

/// The run queued for a keyed async source's first block starts on one thread while the creator's rerun refreshes the
/// block on another: whichever block the run takes, the new one is not overtaken by its own refresh (spec §8).
#[test]
fn a_block_refreshed_as_its_run_starts_is_not_overtaken_by_its_own_refresh() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (version, creator): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = scope.batch(|| {
            let version: SourceHandle<u32> = node!(0);
            let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|version| {
                let number: u32 = *version.get();
                Some(node!(
                    async {
                        SuspendOnce(false).await;
                        number * 10
                    },
                    { key: 0u8 },
                ))
            });
            (version, creator)
        });
        assert!(model::run_one(), "the creator's run, which queues the block's");
        let starter: loom::thread::JoinHandle<()> = loom::thread::spawn(|| {
            let _: bool = model::run_one();
        });
        scope.batch(|| version.set(1));
        scope.flush();
        starter.join().unwrap();
        let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
        scope.settle(&block);
        assert!(block.node.state().get() == State::Ready, "the new block ran to its end");
        assert_eq!(*block.get(), 10, "and its item landed");
    });
}

/// A write lands on a keyed async source whose block has not started, or has suspended, and once its value shows, the
/// creator's rerun refreshes the block, maybe before the writer has stopped the old one: the new block's item lands
/// last (spec §7.3 item 5, §8).
#[test]
fn a_block_refreshed_after_a_write_landed_outlives_its_writer() {
    for started in [false, true] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let (version, creator): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = scope.batch(|| {
                let version: SourceHandle<u32> = node!(0);
                let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|version| {
                    let number: u32 = *version.get();
                    Some(node!(
                        async {
                            SuspendOnce(false).await;
                            number * 10
                        },
                        { key: 0u8 },
                    ))
                });
                (version, creator)
            });
            // The creator's run, which queues the block's, then the block's first poll.
            assert!(model::run_one() && (!started || model::run_one()));
            let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
            let writer: loom::thread::JoinHandle<()> = {
                let block: SourceHandle<u32> = block.clone();
                loom::thread::spawn(move || ModelScope::new().batch(|| block.set(5)))
            };
            while *block.get() != 5 {
                loom::thread::yield_now();
            }
            scope.batch(|| version.set(1));
            scope.settle(&block);
            writer.join().unwrap();
            scope.settle(&block);
            assert!(block.node.state().get() == State::Ready);
            assert_eq!(*block.get(), 10, "the refreshed block's item landed after the write");
        });
    }
}

/// A creator's rerun serves its block's write, which refuses the block it refreshes, and another write, which starts
/// it, while a worker polls: however the start and the cut rerun meet, the next block's write lands (spec §7.4, §8).
#[test]
fn a_block_started_as_the_propagation_window_that_refused_it_settles_costs_the_next_block_no_write() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (written, step, creator): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) =
            scope.batch(|| {
                let written: SourceHandle<u32> = node!(0);
                let step: SourceHandle<u32> = node!(0);
                let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|written, step| {
                    let _ = written.get();
                    let number: u32 = *step.get();
                    Some(node!(
                        async {
                            SuspendOnce(false).await;
                            if *number != 1 {
                                written.set(*number + 1);
                            }
                            emit { node: number * 10 };
                        },
                        { key: 0u8 },
                    ))
                });
                (written, step, creator)
            });
        // The creator's run, which queues the first block's, and that block's first poll, which suspends.
        assert!(model::run_one() && model::run_one());
        // Framed by the step before the block writes, the creator runs once for both propagation windows.
        scope.batch(|| step.set(1));
        assert!(model::run_one(), "the first block's second poll, which writes");
        assert_eq!(*written.get(), 1);
        let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
        with_worker(|| {
            scope.settle(&written);
            scope.settle(&block);
        });
        assert_eq!(*block.get(), 10, "the refreshed block ran");
        scope.batch(|| step.set(2));
        scope.settle(&written);
        scope.settle(&block);
        assert_eq!(*block.get(), 20, "the next block ran");
        assert_eq!(*written.get(), 3, "and its write landed");
        scope.settle(&written);
        // Its value holds a block that writes what it reads, so it supports itself until it is disposed (spec §10.1).
        lithia::dispose(&creator);
    });
}

/// A creator's rerun refreshes a node whose block handed its outputs their loads in the call, maybe before that block's
/// run has started: an output the new block emits nothing to keeps what it awaits (spec §3.7 rule 5, §10.1).
#[test]
fn a_block_refreshed_before_it_starts_leaves_its_outputs_what_they_await() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let made: std::sync::Arc<std::sync::Mutex<Option<(SourceHandle<u32>, SourceHandle<u32>)>>> = Default::default();
        // Not where the first change came before the creator's first run.
        let has_first: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
        let version: SourceHandle<u32> = scope.batch(|| {
            let version: SourceHandle<u32> = node!(1);
            node!(|version| {
                let number: u32 = *version.get();
                let host = node!((first_only: u32, both: u32) {
                    if number == 1 {
                        has_first.store(true, Ordering::SeqCst);
                        emit { first_only: async { 9 } };
                    }
                    emit { both: async move { number } };
                }, { key: 0u8 });
                *made.lock().unwrap() = Some((host.first_only.clone(), host.both.clone()));
            });
            version
        });
        let other: loom::thread::JoinHandle<()> = worker(2);
        scope.batch(|| version.set(2));
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        let (first_only, both): (SourceHandle<u32>, SourceHandle<u32>) = made.lock().unwrap().take().expect("made");
        let expected: (u32, State) =
            if has_first.load(Ordering::SeqCst) { (9, State::Ready) } else { (0, State::Pending) };
        assert_eq!((*first_only.get(), *first_only.node.state().get()), expected);
        assert_eq!((*both.get(), *both.node.state().get()), (2, State::Ready));
    });
}

/// A creator's rerun refreshes a node whose block hands its own value over, while the code of a load of the block before
/// emits another output: whatever the new block emitted stays (spec §3.7 rule 3, §10.1, Keyed nodes).
#[test]
fn what_a_replaced_block_emits_lands_over_nothing_the_new_one_did() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let made: std::sync::Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = Default::default();
        let begun: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
        let version: SourceHandle<u32> = scope.batch(|| {
            let version: SourceHandle<u32> = node!(1);
            node!(|version| {
                let number: u32 = *version.get();
                let begun: std::sync::Arc<AtomicBool> = begun.clone();
                let host = node!((value: u32, slow: u32) {
                    emit { value: number, node: async move { number } };
                    emit { slow: async move {
                        if number == 1 {
                            begun.store(true, Ordering::SeqCst);
                            SuspendOnce(false).await;
                            emit { value: 100 };
                        }
                        number
                    } };
                }, { key: 0u8 });
                *made.lock().unwrap() = Some(host.value.clone());
            });
            version
        });
        while !begun.load(Ordering::SeqCst) {
            assert!(model::run_one(), "the slow load's first poll");
        }
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| version.set(2));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        let value: SourceHandle<u32> = made.lock().unwrap().take().expect("made");
        assert_eq!((*value.get(), *value.node.state().get()), (2, State::Ready));
    });
}

/// A creator's rerun gives a load again that the run before gave no more, while the code of that load emits another output:
/// that was refused, and the load starts anew, or it lands (spec §4.7).
#[test]
fn a_load_given_again_as_an_emit_of_its_code_is_refused_starts_anew() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let made: std::sync::Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = Default::default();
        let begun: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
        // Compared by what it points to, so the load is made of the same each time.
        let gate: std::sync::Arc<Gate> = Default::default();
        let version: SourceHandle<u32> = scope.batch(|| {
            let version: SourceHandle<u32> = node!(1);
            node!(|version| {
                let gives: bool = *version.get() != 2;
                let (begun, gate): (std::sync::Arc<AtomicBool>, std::sync::Arc<Gate>) = (begun.clone(), gate.clone());
                let host = node!((slow: u32 { init: 0 }, value: u32 { init: 0 }) {
                    if gives {
                        emit { slow: async move {
                            begun.store(true, Ordering::SeqCst);
                            gate.passed().await;
                            emit { value: 100 };
                            1
                        } };
                    }
                }, { key: 0u8 });
                *made.lock().unwrap() = Some(host.value.clone());
            });
            version
        });
        while !begun.load(Ordering::SeqCst) {
            assert!(model::run_one(), "the load's first poll");
        }
        // The load is left to the run before, and ends as the next one gives it again.
        scope.batch(|| version.set(2));
        while model::run_one() {}
        gate.open();
        let other: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| version.set(3));
        let _: bool = model::run_one();
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        let value: SourceHandle<u32> = made.lock().unwrap().take().expect("made");
        assert_eq!((*value.get(), *value.state().get()), (100, State::Ready));
    });
}

/// A creator's rerun gives a node another load for its own value, while the code of a load given again emits it: the later of
/// the two stands, whether or not the block has started its own (spec §3.6, §4.7).
#[test]
fn a_loads_code_gives_the_own_value_as_a_refreshed_block_starts_its_load() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let made: std::sync::Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = Default::default();
        let begun: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
        // Whether the maker had given its second load, and whether the other's code saw that as it emitted.
        let given: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
        let emitted_after: std::sync::Arc<AtomicBool> = std::sync::Arc::new(AtomicBool::new(false));
        let seen_after: std::sync::Arc<AtomicBool> = emitted_after.clone();
        let version: SourceHandle<u32> = scope.batch(|| {
            let version: SourceHandle<u32> = node!(1);
            node!(|version| {
                let number: u32 = *version.get();
                let (begun, given): (std::sync::Arc<AtomicBool>, std::sync::Arc<AtomicBool>) =
                    (begun.clone(), given.clone());
                let (emitted_after, now_given): (std::sync::Arc<AtomicBool>, std::sync::Arc<AtomicBool>) =
                    (emitted_after.clone(), given.clone());
                let host = node!((slow: u32 { init: 0 }) {
                    emit { node: async move { number } };
                    emit { slow: async move {
                        begun.store(true, Ordering::SeqCst);
                        SuspendOnce(false).await;
                        emitted_after.store(given.load(Ordering::SeqCst), Ordering::SeqCst);
                        emit { node: async move { 100 } };
                        1
                    } };
                }, { key: 0u8, init: 0u32 });
                now_given.store(number == 2, Ordering::SeqCst);
                *made.lock().unwrap() = Some(host.node.handle().clone());
            });
            version
        });
        while !begun.load(Ordering::SeqCst) {
            assert!(model::run_one(), "the slow load's first poll");
        }
        scope.batch(|| version.set(2));
        let other: loom::thread::JoinHandle<()> = worker(1);
        while model::run_one() {}
        other.join().unwrap();
        while model::run_one() {}
        scope.flush();
        let own: SourceHandle<u32> = made.lock().unwrap().take().expect("made");
        let shown: (u32, State) = (*own.get(), *own.state().get());
        let as_the_later: bool = shown == (100, State::Ready);
        let as_the_earlier: bool = shown == (2, State::Ready) && !seen_after.load(Ordering::SeqCst);
        assert!(as_the_later || as_the_earlier, "the node shows {shown:?}");
    });
}
