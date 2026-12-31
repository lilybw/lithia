// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A disposal met by what the node leaves behind: children yet to run on its last change, nodes that turn constant, and
//! the outputs of a host-node, which go on without it (spec §10.4, §10.5).

use super::*;
use lithia::options::disposed::{self, Disposed};
use std::sync::Mutex as StdMutex;

type Failed = Option<std::sync::Arc<lithia::Failure>>;

/// What the runs of a body saw, in order.
type Seen = std::sync::Arc<StdMutex<Vec<u32>>>;

/// What a disposed node may show; its children run on its last change under each.
const EVERY_DISPOSED: [Disposed; 3] = [disposed::FAIL, disposed::MASK, disposed::PEND];

fn shown(node: &DerivedHandle<u32>) -> (State, u32) {
    (*node.node.state().get(), *node.get())
}

fn message(failure: &Failed) -> Option<String> {
    failure.as_ref().map(|failure: &std::sync::Arc<lithia::Failure>| failure.message.clone())
}

/// Counts its drop.
#[derive(Default)]
struct CountsDrop(std::sync::Arc<StdMutex<u32>>);

impl Drop for CountsDrop {
    fn drop(&mut self) {
        *self.0.lock().unwrap() += 1;
    }
}

/// The count, and what a body captures, dropped once the last clone of it is.
fn counts_drop() -> (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) {
    let drops: std::sync::Arc<StdMutex<u32>> = Default::default();
    (drops.clone(), std::sync::Arc::new(CountsDrop(drops)))
}

/// Runs what is queued here until nothing is, `scope` settled.
fn run_all(scope: &ModelScope) {
    while model::run_one() {}
    scope.flush();
}

/// A node is written, then disposed of, as its child runs on what it had, or on the write: the child ends on the write.
#[test]
fn a_node_is_written_and_disposed_as_its_child_runs() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, child): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
                let x: SourceHandle<u32> = node!(1);
                let child: DerivedHandle<u32> = node!(|x| *x.get() * 2);
                (x, child)
            });
            scope.batch(|| x.set(5));
            scope.batch(|| lithia::dispose(&x));
            scope.flush();
            assert_eq!(shown(&child), (State::Ready, 10));
            assert!(model::quiet(&child));
        });
    });
}

/// The same with a child nothing else keeps, and one below it: the last change goes down the chain, which then goes.
#[test]
fn a_chain_nothing_holds_runs_on_the_last_change_and_is_freed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: Seen = Seen::default();
        let x: SourceHandle<u32> = scope.batch(|| {
            let sees: Seen = seen.clone();
            let x: SourceHandle<u32> = node!(1);
            let doubled: DerivedHandle<u32> = node!(|x| *x.get() * 2);
            let _ = node!(|doubled| sees.lock().unwrap().push(*doubled.get()));
            x
        });
        scope.flush();
        scope.batch(|| x.set(5));
        let runs: loom::thread::JoinHandle<()> = worker(2);
        scope.batch(|| lithia::dispose(&x));
        runs.join().unwrap();
        run_all(&scope);
        assert_eq!(*seen.lock().unwrap(), [2, 10]);
        drop(x);
        assert_eq!(scope.live(), 0);
    });
}

/// The same where a child's body makes another child: the one that its last run replaces doesn't run on the last change.
#[test]
fn what_a_last_run_replaces_does_not_run_on_the_last_change() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: std::sync::Arc<StdMutex<Vec<(u32, u32)>>> = Default::default();
        let (x, outer): (SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let sees: std::sync::Arc<StdMutex<Vec<(u32, u32)>>> = runs.clone();
            let x: SourceHandle<u32> = node!(1);
            let outer: DerivedHandle<()> = node!(|x| {
                let made_on: u32 = *x.get();
                let sees: std::sync::Arc<StdMutex<Vec<(u32, u32)>>> = sees.clone();
                let _ = node!(|x| sees.lock().unwrap().push((*made_on, *x.get())));
            });
            (x, outer)
        });
        scope.flush();
        let others: loom::thread::JoinHandle<()> = worker(2);
        scope.batch(|| {
            x.set(5);
            lithia::dispose(&x);
        });
        others.join().unwrap();
        run_all(&scope);
        assert_eq!(*runs.lock().unwrap(), [(1, 1), (5, 5)]);
        drop(outer);
    });
}

/// A run suspended as its parent is disposed of still reads that parent once it goes on, on whichever thread.
#[test]
fn a_suspended_run_reads_its_parent_as_that_is_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, value): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (x, child) = scope.batch(|| {
            let x: SourceHandle<std::sync::Arc<CountsDrop>> = node!(value);
            let child: DerivedHandle<u32> = node!(async |x| {
                SuspendOnce(false).await;
                let _: lithia::Ref<std::sync::Arc<CountsDrop>> = x.get();
                7
            });
            (x, child)
        });
        assert!(model::run_one(), "the run's first poll");
        let goes_on: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| lithia::dispose(&x));
        goes_on.join().unwrap();
        run_all(&scope);
        assert_eq!(shown(&child), (State::Ready, 7));
        assert_eq!(*drops.lock().unwrap(), 1, "under `disposed: FAIL` the value goes with the last run on it");
    });
}

/// Two parents of a node are disposed of at once: whichever goes last leaves it a constant, which lets go of its body
/// once and ends its value's streams.
#[test]
fn two_parents_are_disposed_at_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, captured): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (a, b, sum) = scope.batch(|| {
            let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2));
            let sum: DerivedHandle<u32> = node!(|a, b| {
                let _: &std::sync::Arc<CountsDrop> = captured;
                *a.get() + *b.get()
            });
            (a, b, sum)
        });
        drop(captured);
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            there.batch(|| lithia::dispose(&a));
            there.flush();
        });
        scope.batch(|| lithia::dispose(&b));
        other.join().unwrap();
        run_all(&scope);
        assert_eq!((shown(&sum), *drops.lock().unwrap()), ((State::Ready, 3), 1));
        assert!(model::quiet(&sum));
        drop(sum);
        assert_eq!(scope.live(), 0);
    });
}

/// A node is disposed of on two threads at once with a write its child has yet to run on: whichever comes second takes
/// nothing from the child, which runs on that.
#[test]
fn a_written_node_is_disposed_twice_at_once() {
    for shows in EVERY_DISPOSED {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let (x, child): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
                let x: SourceHandle<u32> = node!(1, { disposed: shows });
                let child: DerivedHandle<u32> = node!(|x| *x.get() * 10);
                (x, child)
            });
            scope.flush();
            scope.batch(|| x.set(5));
            let again: SourceHandle<u32> = x.clone();
            let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                there.batch(|| lithia::dispose(&again));
                there.flush();
            });
            scope.batch(|| lithia::dispose(&x));
            other.join().unwrap();
            run_all(&scope);
            assert_eq!(shown(&child), (State::Ready, 50));
            assert!(model::quiet(&child));
        });
    }
}

/// A node with a write its child has yet to run on is disposed of as the child's other parent recovers, or fails and
/// recovers after: the child runs on the write.
#[test]
fn a_written_node_is_disposed_as_another_parent_fails_or_recovers() {
    for (shows, recovers) in EVERY_DISPOSED.into_iter().flat_map(|shows: Disposed| [(shows, false), (shows, true)]) {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let (n, x, child) = scope.batch(|| {
                let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1, { disposed: shows }));
                let other: DerivedHandle<u32> = node!(|n| 100 / *n.get());
                let child: DerivedHandle<u32> = node!(|other, x| *other.get() + *x.get(), { resilience: PARTIAL });
                (n, x, child)
            });
            scope.flush();
            if recovers {
                scope.batch(|| n.set(0));
                scope.flush();
            }
            scope.batch(|| x.set(5));
            let changes: SourceHandle<u32> = n.clone();
            let changer: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                there.batch(|| changes.set(if recovers { 2 } else { 0 }));
                there
            });
            scope.batch(|| lithia::dispose(&x));
            scope.flush();
            let there: ModelScope = changer.join().unwrap();
            run_all(&scope);
            there.flush();
            if !recovers {
                scope.batch(|| n.set(2));
                run_all(&scope);
            }
            assert_eq!(*child.get() % 50, 5, "it never ran on the write");
        });
    }
}

/// A node with a write its keyed child has yet to run on is disposed of as the child's creator refreshes it: a run of the
/// child is on the write, and where the disposed node still shows its value, the last has the new captures too.
#[test]
fn a_written_node_is_disposed_as_a_keyed_child_is_refreshed() {
    for shows in EVERY_DISPOSED {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let runs: std::sync::Arc<StdMutex<Vec<(u32, u32)>>> = Default::default();
            let (n, x, creator) = scope.batch(|| {
                let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1, { disposed: shows }));
                let sees: std::sync::Arc<StdMutex<Vec<(u32, u32)>>> = runs.clone();
                let creator: DerivedHandle<()> = node!(|n| {
                    let label: u32 = *n.get();
                    let _ = node!(
                        |x| {
                            let read: u32 = *x.get();
                            sees.lock().unwrap().push((*label, read));
                        },
                        { key: 0u8 }
                    );
                });
                (n, x, creator)
            });
            scope.flush();
            scope.batch(|| x.set(5));
            let refreshes: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                there.batch(|| n.set(2));
                there
            });
            scope.batch(|| lithia::dispose(&x));
            scope.flush();
            let there: ModelScope = refreshes.join().unwrap();
            run_all(&scope);
            there.flush();
            let runs: Vec<(u32, u32)> = runs.lock().unwrap().clone();
            assert!(runs.iter().any(|(_, x): &(u32, u32)| *x == 5), "it never ran on the write");
            if shows != disposed::FAIL {
                assert_eq!(runs.last(), Some(&(2, 5)));
            }
            drop(creator);
        });
    }
}

/// A node is made on one that turns constant: it runs on its value, and is a constant then too, made before that or after.
#[test]
fn a_child_is_made_as_its_parent_becomes_a_constant() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, captured): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (x, node): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let x: SourceHandle<u32> = node!(1);
            let node: DerivedHandle<u32> = node!(|x| *x.get());
            (x, node)
        });
        scope.flush();
        let creator: loom::thread::JoinHandle<(ModelScope, DerivedHandle<u32>)> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let child: DerivedHandle<u32> = there.batch(|| {
                node!(|node| {
                    let _: &std::sync::Arc<CountsDrop> = captured;
                    *node.get() + 1
                })
            });
            drop((node, captured));
            (there, child)
        });
        scope.batch(|| lithia::dispose(&x));
        let (there, child): (ModelScope, DerivedHandle<u32>) = creator.join().unwrap();
        run_all(&scope);
        there.flush();
        assert_eq!((shown(&child), *drops.lock().unwrap()), ((State::Ready, 2), 1), "it kept its body");
        assert_eq!(scope.live(), 0, "the constant above it is held by nothing");
    });
}

/// The last handle of a node drops as it becomes a constant: it is freed once.
#[test]
fn a_node_is_let_go_of_as_it_becomes_a_constant() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, captured): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (x, node): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let x: SourceHandle<u32> = node!(1);
            let node: DerivedHandle<u32> = node!(|x| {
                let _: &std::sync::Arc<CountsDrop> = captured;
                *x.get()
            });
            (x, node)
        });
        drop(captured);
        scope.flush();
        let lets_go: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(node));
        scope.batch(|| lithia::dispose(&x));
        lets_go.join().unwrap();
        run_all(&scope);
        drop(x);
        assert_eq!((scope.live(), *drops.lock().unwrap()), (0, 1));
    });
}

/// A load lands as the only parent of its node is disposed of: the value stands, and the node is a constant after it.
#[test]
fn a_load_lands_as_the_last_parent_of_its_node_is_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, captured): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (x, node): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let x: SourceHandle<u32> = node!(1);
            let node: DerivedHandle<u32> = node!(|x| {
                let (_, x): (&std::sync::Arc<CountsDrop>, u32) = (captured, *x.get());
                emit {
                    node: async move {
                        SuspendOnce(false).await;
                        x + 1
                    },
                }
            });
            (x, node)
        });
        drop(captured);
        assert!(model::run_one() && model::run_one(), "the run, and its load's first poll");
        let lands: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| lithia::dispose(&x));
        lands.join().unwrap();
        run_all(&scope);
        assert_eq!((shown(&node), *drops.lock().unwrap()), ((State::Ready, 2), 1));
        assert!(model::quiet(&node));
    });
}

/// A host-node is disposed of as its output is written from outside: the write stands, and the output's reader has it.
#[test]
fn a_host_node_is_disposed_as_its_output_is_written() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (host, reader) = scope.batch(|| {
            let host = node!((y { init: 1u32 }) {});
            let reader: DerivedHandle<u32> = node!(|host.y| *host.y.get());
            (host, reader)
        });
        scope.flush();
        let y: SourceHandle<u32> = host.y.clone();
        let writer: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            there.batch(|| y.set(5));
            there
        });
        scope.batch(|| lithia::dispose(&host));
        let there: ModelScope = writer.join().unwrap();
        run_all(&scope);
        there.flush();
        assert_eq!((*host.y.get(), *host.y.node.state().get()), (5, State::Ready));
        assert_eq!(shown(&reader), (State::Ready, 5));
        assert!(model::quiet(&reader));
    });
}

/// A host-node is disposed of as a write to its parent frames it and the reader of its output: what the write opened
/// settles, and the output keeps its last value for its reader.
#[test]
fn a_host_node_is_disposed_as_a_write_frames_the_reader_of_its_output() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, step, host, reader) = scope.batch(|| {
            // Two parents, or the write would go unframed.
            let (x, step): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
            let host = node!(|x, step| (y { init: 1u32 }) {
                emit { y: *x.get() + *step.get() };
            });
            let reader: DerivedHandle<u32> = node!(|host.y| *host.y.get());
            (x, step, host, reader)
        });
        scope.flush();
        let writer: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            there.batch(|| x.set(5));
            there
        });
        scope.batch(|| lithia::dispose(&host));
        let there: ModelScope = writer.join().unwrap();
        run_all(&scope);
        there.flush();
        assert_eq!(shown(&reader), (State::Ready, *host.y.get()));
        assert!(model::quiet(&reader));
        drop(step);
    });
}

/// A host-node is disposed of with a write of its output yet to be released, as a new reader of the output frames the
/// write that ran it again: the last change reaches the reader the output had.
#[test]
fn a_host_node_is_disposed_as_a_new_reader_of_its_output_frames_its_run_again() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, host, reader) = scope.batch(|| {
            // One parent each, so the write goes unframed until the new reader is linked.
            let x: SourceHandle<u32> = node!(1);
            let host = node!(|x| (y { init: 1u32 }) {
                emit { y: *x.get() };
            });
            let reader: DerivedHandle<u32> = node!(|host.y| *host.y.get());
            (x, host, reader)
        });
        scope.flush();
        scope.batch(|| x.set(5));
        let y: DerivedHandle<u32> = host.y.clone();
        let run: loom::thread::JoinHandle<()> = worker(1);
        let creator: loom::thread::JoinHandle<(ModelScope, DerivedHandle<u32>)> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let made: DerivedHandle<u32> = there.batch(|| node!(|y| *y.get()));
            (there, made)
        });
        scope.batch(|| lithia::dispose(&host));
        run.join().unwrap();
        let (there, made): (ModelScope, DerivedHandle<u32>) = creator.join().unwrap();
        run_all(&scope);
        there.flush();
        let last: (State, u32) = (State::Ready, *host.y.get());
        assert_eq!((shown(&reader), shown(&made)), (last, last));
        assert!(model::quiet(&reader) && model::quiet(&made));
    });
}

/// A host-node is disposed of as a reader of its output is made: the reader lives, its edge counted once, and hears a
/// later write.
#[test]
fn a_host_node_is_disposed_as_a_reader_of_its_output_is_made() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: Seen = Seen::default();
        let host = scope.batch(|| node!((y { init: 1u32 }) {}));
        let (y, sees): (SourceHandle<u32>, Seen) = (host.y.clone(), seen.clone());
        let creator: loom::thread::JoinHandle<(ModelScope, SourceHandle<u32>)> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            there.batch(|| {
                let _ = node!(|y| sees.lock().unwrap().push(*y.get()));
            });
            (there, y)
        });
        scope.batch(|| lithia::dispose(&host));
        let (there, y): (ModelScope, SourceHandle<u32>) = creator.join().unwrap();
        run_all(&scope);
        there.flush();
        drop(host);
        assert_eq!(there.live(), 1, "the output is held, so it supports its reader");
        there.batch(|| y.set(2));
        there.flush();
        assert_eq!(*seen.lock().unwrap(), [1, 2]);
        drop(y);
        run_all(&scope);
        assert_eq!((scope.live(), there.live()), (0, 0));
    });
}

/// A host-node with an own value is disposed of as its output is written, and one node reads both: it ends on the latest
/// output, and no run is for the edge it lost.
#[test]
fn a_reader_of_both_survives_the_disposal_of_the_host_node() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: Seen = Seen::default();
        let (host, reader) = scope.batch(|| {
            let counts: Seen = runs.clone();
            let host = node!((y { init: 1u32 }) { 10u32 }, { disposed: MASK });
            let reader: DerivedHandle<u32> = node!(|host, host.y| {
                counts.lock().unwrap().push(*host.y.get());
                *host.node.get() + *host.y.get()
            });
            (host, reader)
        });
        scope.flush();
        let y: SourceHandle<u32> = host.y.clone();
        let writer: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            there.batch(|| y.set(5));
            there
        });
        scope.batch(|| lithia::dispose(&host));
        let there: ModelScope = writer.join().unwrap();
        run_all(&scope);
        there.flush();
        assert_eq!(shown(&reader), (State::Ready, 15));
        assert_eq!(*runs.lock().unwrap(), [1, 5], "a run for the disposal");
    });
}

/// The last handle on a reader of a disposed host-node's output drops: the reader goes, and the host-node's record once.
#[test]
fn a_reader_of_a_disposed_hosts_output_drops_its_last_handle() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, value): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (host, reader) = scope.batch(|| {
            let host = node!((y: std::sync::Arc<CountsDrop>) {});
            host.y.set(value);
            let reader: DerivedHandle<u32> = node!(|host.y| {
                let _: lithia::Ref<std::sync::Arc<CountsDrop>> = host.y.get();
                1
            });
            (host, reader)
        });
        scope.flush();
        let lets_go: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(reader));
        scope.batch(|| lithia::dispose(&host));
        assert_eq!(*drops.lock().unwrap(), 0, "the output lives on");
        drop(host);
        lets_go.join().unwrap();
        run_all(&scope);
        assert_eq!((scope.live(), *drops.lock().unwrap()), (0, 1));
    });
}

/// The last handle of an output drops as its host-node is disposed of: the effect on it goes, and all is let go of once.
#[test]
fn the_last_handle_of_an_output_drops_as_its_host_node_is_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (value_drops, value): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (body_drops, captured): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (n, y, node) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (y: std::sync::Arc<CountsDrop>) {
                let _: (&std::sync::Arc<CountsDrop>, lithia::Ref<u32>) = (captured, n.get());
                emit { y: value.clone() };
            });
            let _ = node!(|host.y| {
                let _: lithia::Ref<std::sync::Arc<CountsDrop>> = host.y.get();
            });
            (n, host.y.clone(), host.node)
        });
        drop((captured, value, n));
        scope.flush();
        let lets_go: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(y));
        scope.batch(|| lithia::dispose(&node));
        assert_eq!(*body_drops.lock().unwrap(), 1);
        drop(node);
        lets_go.join().unwrap();
        run_all(&scope);
        assert_eq!(scope.live(), 0);
        assert_eq!((*value_drops.lock().unwrap(), *body_drops.lock().unwrap()), (1, 1));
    });
}

/// A host-node and its output are disposed of at once: the output is a ghost, and its reader settles and goes once.
#[test]
fn a_host_node_and_its_output_are_disposed_at_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (host, reader) = scope.batch(|| {
            let host = node!((y { init: 1u32 }, z { init: 2u32 }) {});
            let reader: DerivedHandle<u32> = node!(|host.y, host.z| *host.y.get() + *host.z.get());
            (host, reader)
        });
        scope.flush();
        let y: SourceHandle<u32> = host.y.clone();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            there.batch(|| lithia::dispose(&y));
            there.flush();
        });
        scope.batch(|| lithia::dispose(&host));
        other.join().unwrap();
        run_all(&scope);
        assert_eq!((*host.y.node.state().get(), *host.z.node.state().get()), (State::Ghost, State::Pending));
        assert_eq!(shown(&reader), (State::Ready, 3));
        assert!(model::quiet(&reader));
        drop((host, reader));
        assert_eq!(scope.live(), 0);
    });
}

/// A host-node is disposed of as its body emits two outputs: each keeps what landed in it, and nothing lands later.
#[test]
fn a_host_node_is_disposed_as_its_body_emits_two_outputs() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, host, reader) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (x: u32, y: u32) { emit { x: *n.get(), y: *n.get() } });
            let reader: DerivedHandle<(u32, u32)> = node!(|host.x, host.y| (*host.x.get(), *host.y.get()));
            (n, host, reader)
        });
        scope.flush();
        scope.batch(|| n.set(2));
        let emits: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| lithia::dispose(&host));
        let held: (u32, u32) = (*host.x.get(), *host.y.get());
        emits.join().unwrap();
        run_all(&scope);
        assert_eq!((*host.x.get(), *host.y.get()), held, "an emit of a disposed host-node landed");
        assert_eq!((*reader.get(), *reader.node.state().get()), (held, State::Ready));
        assert!(model::quiet(&reader));
    });
}

/// A load lands in an output as its host-node is disposed of: it is the output's own, so its value lands, and one that
/// fails with its host-node ends failed by the disposal, whichever came first (spec §10.5).
#[test]
fn a_load_lands_as_its_host_node_is_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (host, reader) = scope.batch(|| {
            let host = node!((a: u32) { emit { a: async { SuspendOnce(false).await; 7 } } });
            let reader: DerivedHandle<u32> = node!(|host.a| *host.a.get());
            (host, reader)
        });
        assert!(model::run_one() && model::run_one(), "the block's run, and its load's first poll");
        let lands: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| lithia::dispose(&host));
        lands.join().unwrap();
        run_all(&scope);
        assert_eq!((*host.a.get(), *host.a.node.state().get()), (7, State::Ready));
        assert_eq!(shown(&reader), (State::Ready, 7));
        assert!(model::quiet(&reader));
    });
}

/// The same for an output that fails with its host-node: it ends failed by the disposal.
#[test]
fn a_load_lands_as_its_host_node_is_disposed_and_fails_it() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let host =
            scope.batch(|| node!((a: u32 { resilience: NONE }) { emit { a: async { SuspendOnce(false).await; 7 } } }));
        assert!(model::run_one() && model::run_one(), "the block's run, and its load's first poll");
        let lands: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| lithia::dispose(&host));
        lands.join().unwrap();
        run_all(&scope);
        let failure: Failed = (*host.a.node.error().get()).clone();
        assert_eq!((*host.a.node.state().get(), message(&failure).as_deref()), (State::Failed, Some("host disposed")));
        assert!(model::quiet(&host.a));
    });
}

/// The parent a host-node failed with recovers as the host-node is disposed of: its output that fails with it ends as the
/// host-node's `disposed` says, and no run comes after the disposal.
#[test]
fn a_parent_recovers_as_the_host_node_is_disposed() {
    for masked in [false, true] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let runs: Seen = Seen::default();
            let counts: Seen = runs.clone();
            let (n, host) = scope.batch(|| {
                let n: SourceHandle<u32> = node!(1);
                let parent: DerivedHandle<u32> = node!(|n| 6 / *n.get());
                let body_counts: Seen = counts;
                let host = if masked {
                    let host = node!(|parent| (y: u32 { resilience: NONE }) {
                        body_counts.lock().unwrap().push(*parent.get());
                        emit { y: 4 };
                    }, { resilience: NONE, disposed: MASK });
                    (host.y.clone(), Box::new(move || lithia::dispose(&host)) as Box<dyn Fn() + Send>)
                } else {
                    let host = node!(|parent| (y: u32 { resilience: NONE }) {
                        body_counts.lock().unwrap().push(*parent.get());
                        emit { y: 4 };
                    }, { resilience: NONE });
                    (host.y.clone(), Box::new(move || lithia::dispose(&host)) as Box<dyn Fn() + Send>)
                };
                (n, host)
            });
            let (y, dispose): (DerivedHandle<u32>, Box<dyn Fn() + Send>) = host;
            scope.flush();
            scope.batch(|| n.set(0));
            scope.flush();
            assert_eq!(*y.node.state().get(), State::Failed);
            scope.batch(|| n.set(1));
            let recovers: loom::thread::JoinHandle<()> = worker(2);
            scope.batch(dispose);
            let ran: usize = runs.lock().unwrap().len();
            recovers.join().unwrap();
            run_all(&scope);
            let failure: Failed = (*y.node.error().get()).clone();
            if masked {
                assert_eq!((shown(&y), message(&failure)), ((State::Ready, 4), None));
            } else {
                assert_eq!(
                    (*y.node.state().get(), message(&failure).as_deref()),
                    (State::Failed, Some("host disposed"))
                );
            }
            assert!(runs.lock().unwrap().len() <= ran + 1, "a run after the disposal");
            assert!(model::quiet(&y));
        });
    }
}

/// The last outside handle of a scoped output drops as its host-node is disposed of: its reader loses support once, and
/// goes; the reader of the other output stays while that is held.
#[test]
fn a_scoped_output_is_let_go_of_as_its_host_node_is_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, y, node) = scope.batch(|| {
            let host = node!((x: u32, y: u32) {});
            (host.x.clone(), host.y.clone(), host.node)
        });
        x.node.scope();
        scope.batch(|| {
            let _: DerivedHandle<u32> = node!(|x| *x.get());
            let _: DerivedHandle<u32> = node!(|y| *y.get());
        });
        run_all(&scope);
        let lets_go: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(x));
        scope.batch(|| lithia::dispose(&node));
        lets_go.join().unwrap();
        run_all(&scope);
        assert_eq!(scope.live(), 1, "the reader of the output that is held, and no other");
        drop(y);
        run_all(&scope);
        assert_eq!(scope.live(), 0);
    });
}

/// The last handle on a host-node drops as a reader of its output is made, and held: the body and the value are there
/// while the reader is, and go with it.
#[test]
fn a_host_node_is_let_go_of_as_a_reader_of_its_output_is_made() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (drops, captured): (std::sync::Arc<StdMutex<u32>>, std::sync::Arc<CountsDrop>) = counts_drop();
        let (n, y, node) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (y: u32) {
                let _: &std::sync::Arc<CountsDrop> = captured;
                emit { y: *n.get() };
            });
            (n, host.y.clone(), host.node)
        });
        drop(captured);
        scope.flush();
        let creator: loom::thread::JoinHandle<(ModelScope, DerivedHandle<u32>)> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let reader: DerivedHandle<u32> = there.batch(|| node!(|y| *y.get()));
            drop(y);
            (there, reader)
        });
        drop(node);
        let (there, reader): (ModelScope, DerivedHandle<u32>) = creator.join().unwrap();
        scope.batch(|| n.set(2));
        run_all(&scope);
        there.flush();
        assert_eq!((shown(&reader), *drops.lock().unwrap()), ((State::Ready, 2), 0));
        // The source it reads holds the host-node too.
        drop((n, reader));
        run_all(&scope);
        assert_eq!(*drops.lock().unwrap(), 1);
        assert_eq!((scope.live(), there.live()), (0, 0));
    });
}
