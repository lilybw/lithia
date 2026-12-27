// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! One async source block met by all that moves it: a write to its node, a keyed refresh that brings the next block, its
//! start, and the cut rerun of a block refused by the writer check (spec §7.3 items 4 and 5, §7.4, §8). Disposal and a
//! block that panics are not in these models.

use super::*;
use std::sync::Mutex as StdMutex;

/// What a block's node and its creator's runs did, for a model to compare; `std`'s, as captures compare it by pointer.
#[derive(Default)]
struct Seen {
    /// The blocks started, by the number each was brought with.
    started: StdMutex<Vec<u32>>,
    /// The newest number a run of the creator began to bring, and the newest it has brought.
    bringing: StdMutex<u32>,
    brought: StdMutex<u32>,
    /// The runs of the creator that released its children, and with them the propagation windows they served.
    released: StdMutex<Vec<u32>>,
}

/// A read made without loom seeing it: what it orders, the engine's own locks order.
fn now<T: Clone>(of: &StdMutex<T>) -> T {
    of.lock().unwrap().clone()
}

/// The value a block brought with `number` lands, and the value a write from outside does.
const fn landed(number: u32) -> u32 {
    number * 10
}
const WRITTEN: u32 = 5;

/// The last block brought, `last`, ran at most once, and landed unless the write came after it was brought.
fn check_last(seen: &Seen, value: u32, state: State, last: u32, write: Write, brought_as: BroughtAs) {
    assert!(state == State::Ready, "nothing is left to run: {state:?}");
    let mut started: Vec<u32> = now(&seen.started);
    if matches!(brought_as, BroughtAs::Load) {
        started.sort_unstable();
    }
    let mut once: Vec<u32> = started.clone();
    once.dedup();
    assert_eq!(started, once, "a block started twice");
    assert!(started.is_sorted(), "a block started after one brought later: {started:?}");
    if write.before == last {
        assert_eq!(value, WRITTEN, "a block landed over the write that followed it: {started:?}");
    } else if write.after < last {
        assert_eq!(value, landed(last), "the last block brought did not land: {started:?}");
        assert_eq!(started.last(), Some(&last));
    } else {
        assert!(value == WRITTEN || value == landed(last), "{value} of {started:?}");
    }
}

/// What a refresh brings. A block starts once the one before has stopped; a load whose worker already took it up as it
/// was dropped may start beside the next one, and what it gives lands nowhere.
#[derive(Clone, Copy)]
enum BroughtAs {
    Block,
    Load,
}

/// The newest block brought before a write began, and the newest one being brought once it had landed.
#[derive(Clone, Copy)]
struct Write {
    before: u32,
    after: u32,
}

/// Writes the block's node from outside.
fn write(block: &SourceHandle<u32>, seen: &Seen) -> Write {
    let before: u32 = now(&seen.brought);
    ModelScope::new().batch(|| block.set(WRITTEN));
    Write { before, after: now(&seen.bringing) }
}

/// Writes the block's node from outside on a thread of its own, which polls one task before or after, as a worker does.
fn write_beside_a_poll(block: &SourceHandle<u32>, seen: &std::sync::Arc<Seen>, polls_first: bool) -> WriterThread {
    let (block, seen): (SourceHandle<u32>, std::sync::Arc<Seen>) = (block.clone(), seen.clone());
    loom::thread::spawn(move || {
        if polls_first {
            let _: bool = model::run_one();
        }
        let write: Write = write(&block, &seen);
        if !polls_first {
            let _: bool = model::run_one();
        }
        write
    })
}

type WriterThread = loom::thread::JoinHandle<Write>;

/// Notes that the block `number` started, and suspends once.
async fn started(number: u32, seen: &Seen) {
    seen.started.lock().unwrap().push(number);
    SuspendOnce(false).await;
}

#[test]
fn a_write_a_refresh_and_a_start_leave_the_last_block_brought_to_land_unless_the_write_follows_it() {
    a_write_a_refresh_and_a_start_race(BroughtAs::Block, |number: u32, seen: std::sync::Arc<Seen>| {
        node!(
            async {
                started(*number, seen).await;
                emit { node: landed(*number) };
            },
            { key: 0u8 },
        )
    });
}

/// The same, of a block that only awaits its node's value: what a refresh brings is a load.
#[test]
fn a_write_a_refresh_and_a_start_leave_the_last_load_brought_to_land_unless_the_write_follows_it() {
    a_write_a_refresh_and_a_start_race(BroughtAs::Load, |number: u32, seen: std::sync::Arc<Seen>| {
        node!(
            async {
                started(*number, seen).await;
                landed(*number)
            },
            { key: 0u8 },
        )
    });
}

/// A write to a keyed async source, a refresh of its block and the start of either block meet in every order, the first
/// block not started or suspended: the last one brought runs once and lands, unless the write follows it.
fn a_write_a_refresh_and_a_start_race(
    brought_as: BroughtAs,
    bring: fn(u32, std::sync::Arc<Seen>) -> SourceHandle<u32>,
) {
    for (first_started, polls_first) in [(false, false), (false, true), (true, false), (true, true)] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let seen: std::sync::Arc<Seen> = Default::default();
            let (version, creator): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = scope.batch(|| {
                let version: SourceHandle<u32> = node!(1);
                let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|version| {
                    let number: u32 = *version.get();
                    *seen.bringing.lock().unwrap() = number;
                    let block: SourceHandle<u32> = bring(number, seen.clone());
                    *seen.brought.lock().unwrap() = number;
                    Some(block)
                });
                (version, creator)
            });
            // The creator's run, which queues the first block's, then maybe that block's first poll.
            assert!(model::run_one() && (!first_started || model::run_one()));
            let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
            let writer: WriterThread = write_beside_a_poll(&block, &seen, polls_first);
            scope.batch(|| version.set(2));
            scope.flush();
            let write: Write = writer.join().unwrap();
            scope.settle(&block);
            check_last(&seen, *block.get(), *block.node.state().get(), 2, write, brought_as);
        });
    }
}

/// In a block while it runs: notes that it started, and as it is dropped, that it stopped.
struct Running(u32, std::sync::Arc<StdMutex<Vec<u32>>>);

impl Running {
    fn new(number: u32, running: &std::sync::Arc<StdMutex<Vec<u32>>>) -> Running {
        running.lock().unwrap().push(number);
        Running(number, running.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.1.lock().unwrap().retain(|number: &u32| *number != self.0);
    }
}

/// A write lands while a refresh brings the next block, which starts and suspends: the write's success leaves the node
/// `Pending` for that block, which has yet to give its item (spec §7.3 item 5, §8).
fn a_write_races_the_block_a_refresh_brings(make: fn(u32, std::sync::Arc<StdMutex<Vec<u32>>>) -> SourceHandle<u32>) {
    check(move || {
        let scope: ModelScope = ModelScope::new();
        let running: std::sync::Arc<StdMutex<Vec<u32>>> = Default::default();
        let (version, creator): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = scope.batch(|| {
            let version: SourceHandle<u32> = node!(1);
            let creator: DerivedHandle<Option<SourceHandle<u32>>> = node!(|version| {
                let number: u32 = *version.get();
                Some(make(number, running.clone()))
            });
            (version, creator)
        });
        assert!(model::run_one(), "the creator's run, which queues the first block's");
        let block: SourceHandle<u32> = (*creator.get()).clone().expect("block");
        let writer: loom::thread::JoinHandle<()> = {
            let block: SourceHandle<u32> = block.clone();
            loom::thread::spawn(move || ModelScope::new().batch(|| block.set(WRITTEN)))
        };
        // The creator's rerun, and the first poll of the block it brings.
        scope.batch(|| version.set(2));
        scope.flush();
        writer.join().unwrap();
        scope.flush();
        // Either a block is in place, suspended without an item, or the write's value is the last.
        let expected: State = if now(&running).is_empty() { State::Ready } else { State::Pending };
        assert_eq!(*block.node.state().get(), expected);
        // Another write stops the block, which waits for good.
        scope.batch(|| block.set(WRITTEN + 1));
        scope.settle(&block);
        assert_eq!((*block.get(), *block.node.state().get()), (WRITTEN + 1, State::Ready));
    });
}

#[test]
fn a_write_leaves_the_pending_of_the_block_that_came_after_it() {
    a_write_races_the_block_a_refresh_brings(|number: u32, running: std::sync::Arc<StdMutex<Vec<u32>>>| {
        node!(
            async {
                let _running: Running = Running::new(*number, running);
                std::future::pending::<()>().await;
                emit { node: 0u32 };
            },
            { key: 0u8 },
        )
    });
}

/// The same, of a block that only awaits its node's value: that load is what the node waits for.
#[test]
fn a_write_leaves_the_pending_of_the_load_that_came_after_it() {
    a_write_races_the_block_a_refresh_brings(|number: u32, running: std::sync::Arc<StdMutex<Vec<u32>>>| {
        node!(
            async {
                let _running: Running = Running::new(*number, running);
                std::future::pending::<u32>().await
            },
            { key: 0u8 },
        )
    });
}

/// A creator whose keyed async source block writes a node the creator reads, so the next block is refused where that
/// write's propagation window brings it, and starts from the step's (spec §7.4).
struct Refused {
    scope: ModelScope,
    seen: std::sync::Arc<Seen>,
    /// What a block writes, one more than its number, but for block 1, which writes nothing.
    written: SourceHandle<u32>,
    step: SourceHandle<u32>,
    /// Its value holds `block`, which writes what it reads: it supports itself until disposed (spec §10.1).
    creator: DerivedHandle<Brought>,
    block: SourceHandle<u32>,
    /// Runs as a run of the creator releases its children, and notes that run's number.
    _child: DerivedHandle<()>,
}

/// A creator's value: the number of the block its run brought, and that block's node.
type Brought = Option<(u32, SourceHandle<u32>)>;

impl Refused {
    /// Up to block 0's write, which its creator is framed for beside the step to 1: its next run brings block 1.
    fn new() -> Refused {
        let scope: ModelScope = ModelScope::new();
        let seen: std::sync::Arc<Seen> = Default::default();
        let (written, step, creator): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<Brought>) =
            scope.batch(|| {
                let written: SourceHandle<u32> = node!(0);
                let step: SourceHandle<u32> = node!(0);
                let creator: DerivedHandle<Brought> = node!(|written, step| {
                    let _ = written.get();
                    let number: u32 = *step.get();
                    *seen.bringing.lock().unwrap() = number;
                    let block: SourceHandle<u32> = node!(
                        async {
                            seen.started.lock().unwrap().push(*number);
                            SuspendOnce(false).await;
                            if *number != 1 {
                                written.set(*number + 1);
                            }
                            emit { node: landed(*number) };
                        },
                        { key: 0u8 },
                    );
                    *seen.brought.lock().unwrap() = number;
                    Some((number, block))
                });
                (written, step, creator)
            });
        // The creator's run, which queues block 0's, and that block's first poll, which suspends.
        assert!(model::run_one() && model::run_one());
        scope.batch(|| step.set(1));
        assert!(model::run_one(), "block 0's second poll, which writes");
        assert_eq!(*written.get(), 1);
        let (_, block): (u32, SourceHandle<u32>) = (*creator.get()).clone().expect("block");
        let child: DerivedHandle<()> = scope.batch(|| {
            node!(|creator| {
                if let Some((number, _)) = &*creator.get() {
                    seen.released.lock().unwrap().push(*number);
                }
            })
        });
        assert!(model::run_one(), "the child's first run");
        Refused { scope, seen, written, step, creator, block, _child: child }
    }

    fn settle(&self) {
        self.scope.settle(&self.written);
        self.scope.settle(&self.block);
    }

    /// Block 2, brought with nothing else under way, lands, and its write of `written` with it.
    fn brings_the_next_block(&self) {
        self.scope.batch(|| self.step.set(2));
        self.settle();
        self.check_next();
    }

    fn check_next(&self) {
        let started: Vec<u32> = now(&self.seen.started);
        assert_eq!(started.iter().filter(|number: &&u32| **number == 2).count(), 1, "{started:?}");
        assert_eq!(*self.block.get(), landed(2), "the next block landed: {started:?}");
        // Where one run brought both, block 2 is itself the block refused, and leaves alone what block 0 wrote there.
        let expected: u32 = if now(&self.seen.released).contains(&1) { 3 } else { *self.written.get() };
        assert_eq!(*self.written.get(), expected, "and the write it made: {started:?}");
        lithia::dispose(&self.creator);
    }
}

/// A block refused in one propagation window starts from another while that window's cut rerun and a write from outside
/// come: the block lands unless the write follows it, and neither costs the next block its value or its write.
#[test]
fn a_write_and_the_cut_rerun_of_a_refused_block_cost_the_next_block_nothing() {
    for polls_first in [false, true] {
        check(move || {
            let refused: Refused = Refused::new();
            let writer: WriterThread = write_beside_a_poll(&refused.block, &refused.seen, polls_first);
            refused.scope.flush();
            let write: Write = writer.join().unwrap();
            refused.settle();
            check_last(
                &refused.seen,
                *refused.block.get(),
                *refused.block.node.state().get(),
                1,
                write,
                BroughtAs::Block,
            );
            refused.brings_the_next_block();
        });
    }
}

/// The next block is brought while the block before it is refused in one propagation window, starts from another and has
/// its cut rerun: the next block runs once and lands, and so does the write it makes.
#[test]
fn a_refresh_racing_the_cut_rerun_of_a_refused_block_brings_one_that_lands_with_its_writes() {
    check(|| {
        let refused: Refused = Refused::new();
        let starter: loom::thread::JoinHandle<()> = loom::thread::spawn(|| {
            let _: bool = model::run_one();
            let _: bool = model::run_one();
        });
        refused.scope.batch(|| refused.step.set(2));
        refused.scope.flush();
        starter.join().unwrap();
        refused.settle();
        refused.check_next();
    });
}
