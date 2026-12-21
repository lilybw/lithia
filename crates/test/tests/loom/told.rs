// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node tells its state and error readers: tells racing each other, its phase and its readers end told what
//! it holds, and a reader that sees a tell's stamp reads what it told (spec §3.4, §7.6, §11.4 step 1).

use super::*;
use lithia::__private::model::ToldModel;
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

/// A told protocol of its own: a settled source, which no run or write changes meanwhile.
fn told_model(scope: &ModelScope) -> (SourceNode<u32>, Arc<ToldModel>) {
    let node: SourceNode<u32> = scope.batch(|| node!(0));
    let told: Arc<ToldModel> = Arc::new(ToldModel::of(&node));
    (node, told)
}

/// One tell on another thread records a failure while this one clears it and tells: the second tell finds the first
/// under way, waits for it, and tells the success it would miss if it found the state told already (spec §11.4 step 1).
#[test]
fn a_tell_racing_a_success_ends_told_what_the_node_holds() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, told): (SourceNode<u32>, Arc<ToldModel>) = told_model(&scope);
        told.fail();
        let other: loom::thread::JoinHandle<()> = {
            let told: Arc<ToldModel> = told.clone();
            loom::thread::spawn(move || {
                told.tell();
            })
        };
        told.succeed();
        told.tell();
        other.join().unwrap();
        assert!(same(&told.told(), &told.held()), "told {:?}, holds {:?}", told.told(), told.held());
        assert_eq!(told.told().0, State::Ready);
    });
}

/// Two failures, each told on its own thread: the kind stays `Failed`, so only the locked compare of the errors can
/// tell the second, and it ends told the error the node holds (spec §3.4, §7.6).
#[test]
fn two_failures_told_at_once_end_told_the_error_held() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, told): (SourceNode<u32>, Arc<ToldModel>) = told_model(&scope);
        let other: loom::thread::JoinHandle<()> = {
            let told: Arc<ToldModel> = told.clone();
            loom::thread::spawn(move || {
                told.fail();
                told.tell();
            })
        };
        told.fail();
        told.tell();
        other.join().unwrap();
        let (state, error): Seen = told.told();
        assert_eq!(state, State::Failed);
        assert!(error.is_some() && same(&(state, error), &told.held()), "the error told is not the one held");
    });
}

/// A run shows its `Pending` and tells it while an item's success clears it and tells: what is told follows the
/// phase, whichever lands first, and a passing `Pending` never shown is never told (spec §7.6).
#[test]
fn a_shown_pending_racing_an_item_ends_told_as_the_phase_says() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, told): (SourceNode<u32>, Arc<ToldModel>) = told_model(&scope);
        told.fail();
        told.tell();
        let other: loom::thread::JoinHandle<()> = {
            let told: Arc<ToldModel> = told.clone();
            loom::thread::spawn(move || {
                told.begin_run();
                told.show_pending();
                told.tell();
            })
        };
        told.succeed();
        told.tell();
        other.join().unwrap();
        let held: Seen = told.held();
        assert!(same(&told.told(), &held), "told {:?}, holds {:?}", told.told(), held);
        assert!(held.1.is_none() || held.0 == State::Pending, "an error outlived the success");
    });
}

/// A reader loads the told stamp, then the state and error, while another thread tells a failure: a reader that sees
/// the tell's stamp reads what it told, since the state and error are stored before the stamp (spec §11.4 step 5).
#[test]
fn a_reader_that_sees_a_tells_stamp_reads_what_it_told() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, told): (SourceNode<u32>, Arc<ToldModel>) = told_model(&scope);
        told.fail();
        let other: loom::thread::JoinHandle<u64> = {
            let told: Arc<ToldModel> = told.clone();
            loom::thread::spawn(move || told.tell())
        };
        let stamp: u64 = told.told_stamp();
        let seen: Seen = told.told();
        let stamped: u64 = other.join().unwrap();
        assert_ne!(stamped, 0, "the failure was not told");
        if stamp == stamped {
            assert!(same(&seen, &told.told()), "read {seen:?} after the stamp of {:?}", told.told());
        } else {
            assert_eq!(stamp, 0);
        }
    });
}

/// Two tells of one shown `Pending` race: the one that finds it told already reads the stamp the other took, so the
/// release it rides on carries the change to readers that have not seen it (spec §7.6).
#[test]
fn a_tell_that_finds_the_state_told_already_sees_its_stamp() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (_node, told): (SourceNode<u32>, Arc<ToldModel>) = told_model(&scope);
        told.begin_run();
        told.show_pending();
        let other: loom::thread::JoinHandle<(u64, u64)> = {
            let told: Arc<ToldModel> = told.clone();
            loom::thread::spawn(move || (told.tell(), told.told_stamp()))
        };
        let mine: (u64, u64) = (told.tell(), told.told_stamp());
        let theirs: (u64, u64) = other.join().unwrap();
        let last: u64 = told.told_stamp();
        assert_eq!(told.told().0, State::Pending);
        for (stamp, seen) in [mine, theirs] {
            assert!(
                stamp != 0 || seen == last,
                "a tell found `Pending` told already but read the told stamp {seen}, not {last}"
            );
        }
    });
}

/// A write supersedes an async node's run while the worker polls it, and the run that follows shows its `Pending`:
/// whichever tell lands first, the reader of the node's state ends on what the node holds (spec §7.3 item 4, §7.6).
#[test]
fn a_superseded_run_and_its_successor_leave_the_state_reader_told() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (input, slow, seen): (SourceNode<u32>, DerivedNode<u32>, DerivedNode<State>) = scope.batch(|| {
                let input: SourceNode<u32> = node!(1);
                let slow: DerivedNode<u32> = node!(async |input| {
                    let value: u32 = *input.get();
                    SuspendOnce(false).await;
                    value
                });
                let seen: DerivedNode<State> = node!(|slow.node.state() as state| *state.get(), { init: State::Ghost });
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
            let told: ToldModel = ToldModel::of(&slow);
            assert!(same(&told.told(), &told.held()), "told {:?}, holds {:?}", told.told(), told.held());
            assert_eq!((*seen.get(), *slow.get()), (State::Ready, 2));
        });
    });
}

/// An async source's block panics on the worker while a write stops it: the run's tells and the delivery's race, and
/// whichever lands first, its readers end on what it holds (spec §3.4, §7.3 item 5, §7.6).
#[test]
fn a_block_failing_while_written_ends_told_as_it_holds() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (block, seen): (SourceNode<u32>, DerivedNode<(State, bool)>) = scope.batch(|| {
                let block: SourceNode<u32> = node!(async {
                    SuspendOnce(false).await;
                    100 / std::hint::black_box(0_u32)
                });
                let seen: DerivedNode<(State, bool)> = node!(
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
            let told: ToldModel = ToldModel::of(&block);
            assert!(same(&told.told(), &told.held()), "told {:?}, holds {:?}", told.told(), told.held());
            assert_eq!(
                *seen.get(),
                (State::Ready, false),
                "told {:?}, holds {:?}, value {}",
                told.told(),
                told.held(),
                *block.get()
            );
            assert_eq!(*block.get(), 5);
        });
    });
}
