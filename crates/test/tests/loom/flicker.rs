// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Flicker suppression: stabilizations racing each other, the phase and the readers end on what the node holds,
//! and a reader that sees a stabilization's stamp reads what it stabilized (spec §3.4, §7.6, §11.4 step 1).

use super::*;
use lithia::__private::model::FlickerModel;
use lithia::Failure;

/// A state and an error, the error compared by identity.
type Seen = (State, Option<std::sync::Arc<Failure>>);

/// Whether `a` and `b` name the same state and the same error, or both none.
fn same(a: &Seen, b: &Seen) -> bool {
    let error: bool = match (&a.1, &b.1) {
        (Some(x), Some(y)) => std::sync::Arc::ptr_eq(x, y),
        (x, y) => x.is_none() && y.is_none(),
    };
    a.0 == b.0 && error
}

/// A node's flicker suppression on its own: a settled source, which no run or write changes meanwhile.
fn flicker_model(scope: &ModelScope) -> (SourceHandle<u32>, Arc<FlickerModel>) {
    let node: SourceHandle<u32> = scope.batch(|| node!(0));
    let flicker: Arc<FlickerModel> = Arc::new(FlickerModel::of(&node));
    (node, flicker)
}

/// One stabilization records a failure on another thread while this one clears it and stabilizes: the second waits
/// for the first, and stabilizes the success it would miss if it found the state stabilized already (spec §11.4).
#[test]
fn a_stabilization_racing_a_success_ends_stabilized_as_the_node_holds() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, flicker): (SourceHandle<u32>, Arc<FlickerModel>) = flicker_model(&scope);
        flicker.fail();
        let other: loom::thread::JoinHandle<()> = {
            let flicker: Arc<FlickerModel> = flicker.clone();
            loom::thread::spawn(move || {
                flicker.stabilize();
            })
        };
        flicker.succeed();
        flicker.stabilize();
        other.join().unwrap();
        assert!(
            same(&flicker.stabilized(), &flicker.held()),
            "stabilized {:?}, holds {:?}",
            flicker.stabilized(),
            flicker.held()
        );
        assert_eq!(flicker.stabilized().0, State::Ready);
    });
}

/// Two failures, each stabilized on its own thread: the kind stays `Failed`, so only the locked compare of the errors
/// can find the second's change, and it ends stabilized on the error the node holds (spec §3.4, §7.6).
#[test]
fn two_failures_stabilized_at_once_end_stabilized_on_the_error_held() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, flicker): (SourceHandle<u32>, Arc<FlickerModel>) = flicker_model(&scope);
        let other: loom::thread::JoinHandle<()> = {
            let flicker: Arc<FlickerModel> = flicker.clone();
            loom::thread::spawn(move || {
                flicker.fail();
                flicker.stabilize();
            })
        };
        flicker.fail();
        flicker.stabilize();
        other.join().unwrap();
        let (state, error): Seen = flicker.stabilized();
        assert_eq!(state, State::Failed);
        assert!(error.is_some() && same(&(state, error), &flicker.held()), "the stabilized error is not the one held");
    });
}

/// A run lets its `Pending` be stabilized and stabilizes it while an item's success clears it and stabilizes: what
/// is stabilized follows the phase, whichever lands first, and a passing `Pending` is never stabilized (spec §7.6).
#[test]
fn a_stabilized_pending_racing_an_item_ends_stabilized_as_the_phase_says() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, flicker): (SourceHandle<u32>, Arc<FlickerModel>) = flicker_model(&scope);
        flicker.fail();
        flicker.stabilize();
        let other: loom::thread::JoinHandle<()> = {
            let flicker: Arc<FlickerModel> = flicker.clone();
            loom::thread::spawn(move || {
                flicker.begin_run();
                flicker.show_pending();
                flicker.stabilize();
            })
        };
        flicker.succeed();
        flicker.stabilize();
        other.join().unwrap();
        let held: Seen = flicker.held();
        assert!(same(&flicker.stabilized(), &held), "stabilized {:?}, holds {:?}", flicker.stabilized(), held);
        assert!(held.1.is_none() || held.0 == State::Pending, "an error outlived the success");
    });
}

/// A reader loads the stabilized stamp, then the state and error, while another thread stabilizes a failure: one that
/// sees the stamp reads what it stabilized, as the state and error are stored before it (spec §11.4 step 5).
#[test]
fn a_reader_that_sees_a_stabilizations_stamp_reads_what_it_stabilized() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, flicker): (SourceHandle<u32>, Arc<FlickerModel>) = flicker_model(&scope);
        flicker.fail();
        let other: loom::thread::JoinHandle<u64> = {
            let flicker: Arc<FlickerModel> = flicker.clone();
            loom::thread::spawn(move || flicker.stabilize())
        };
        let stamp: u64 = flicker.stabilized_stamp();
        let seen: Seen = flicker.stabilized();
        let stamped: u64 = other.join().unwrap();
        assert_ne!(stamped, 0, "the failure was not stabilized");
        if stamp == stamped {
            assert!(same(&seen, &flicker.stabilized()), "read {seen:?} after the stamp of {:?}", flicker.stabilized());
        } else {
            assert_eq!(stamp, 0);
        }
    });
}

/// Two stabilizations of one `Pending` race: the one that finds it stabilized already reads the stamp the other took,
/// so the release it rides on carries the change to readers that have not seen it (spec §7.6).
#[test]
fn a_stabilization_that_finds_the_state_stabilized_already_sees_its_stamp() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, flicker): (SourceHandle<u32>, Arc<FlickerModel>) = flicker_model(&scope);
        flicker.begin_run();
        flicker.show_pending();
        let other: loom::thread::JoinHandle<(u64, u64)> = {
            let flicker: Arc<FlickerModel> = flicker.clone();
            loom::thread::spawn(move || (flicker.stabilize(), flicker.stabilized_stamp()))
        };
        let mine: (u64, u64) = (flicker.stabilize(), flicker.stabilized_stamp());
        let theirs: (u64, u64) = other.join().unwrap();
        let last: u64 = flicker.stabilized_stamp();
        assert_eq!(flicker.stabilized().0, State::Pending);
        for (stamp, seen) in [mine, theirs] {
            assert!(
                stamp != 0 || seen == last,
                "a stabilization found `Pending` stabilized already but read the stabilized stamp {seen}, not {last}"
            );
        }
    });
}

/// A write supersedes an async node's run while the worker polls it, and its successor's `Pending` is stabilized:
/// whichever stabilization lands first, the state's reader ends on what the node holds (spec §7.3 item 4, §7.6).
#[test]
fn a_superseded_run_and_its_successor_leave_the_state_stabilized() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (input, slow, seen): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<State>) =
                scope.batch(|| {
                    let input: SourceHandle<u32> = node!(1);
                    let slow: DerivedHandle<u32> = node!(async |input| {
                        let value: u32 = *input.get();
                        SuspendOnce(false).await;
                        value
                    });
                    let seen: DerivedHandle<State> =
                        node!(|slow.node.state() as state| *state.get(), { init: State::Ghost });
                    (input, slow, seen)
                });
            model::run_one();
            scope.batch(|| input.set(2));
            scope.settle(&input);
            while !(model::quiet(&slow) && model::quiet(&seen)) {
                if !model::run_one() {
                    loom::thread::yield_now();
                }
            }
            let flicker: FlickerModel = FlickerModel::of(&slow);
            assert!(
                same(&flicker.stabilized(), &flicker.held()),
                "stabilized {:?}, holds {:?}",
                flicker.stabilized(),
                flicker.held()
            );
            assert_eq!((*seen.get(), *slow.get()), (State::Ready, 2));
        });
    });
}

/// An async source's block panics on the worker while a write stops it: the run's stabilizations and the delivery's
/// race, and whichever lands first, its readers end on what it holds (spec §3.4, §7.3 item 5, §7.6).
#[test]
fn a_block_failing_while_written_ends_stabilized_as_it_holds() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (block, seen): (SourceHandle<u32>, DerivedHandle<(State, bool)>) = scope.batch(|| {
                let block: SourceHandle<u32> = node!(async {
                    SuspendOnce(false).await;
                    emit { node: 100 / std::hint::black_box(0_u32) };
                });
                let seen: DerivedHandle<(State, bool)> = node!(
                    |block.node.state() as state, block.node.error() as error| (*state.get(), error.get().is_some()),
                    { init: (State::Ghost, true) },
                );
                (block, seen)
            });
            model::run_one();
            scope.batch(|| block.set(5));
            scope.settle(&block);
            while !(model::quiet(&block) && model::quiet(&seen)) {
                if !model::run_one() {
                    loom::thread::yield_now();
                }
            }
            let flicker: FlickerModel = FlickerModel::of(&block);
            assert!(
                same(&flicker.stabilized(), &flicker.held()),
                "stabilized {:?}, holds {:?}",
                flicker.stabilized(),
                flicker.held()
            );
            assert_eq!(
                *seen.get(),
                (State::Ready, false),
                "stabilized {:?}, holds {:?}, value {}",
                flicker.stabilized(),
                flicker.held(),
                *block.get()
            );
            assert_eq!(*block.get(), 5);
        });
    });
}
