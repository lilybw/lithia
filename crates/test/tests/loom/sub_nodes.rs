// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: writes to different sub-nodes of one node, racing, rerun each one's readers once (spec §7.6).

use super::*;
lithia::__lita_access!("a9db1e1b");
use lithia_access::{Options, SubNode, SubNodeSet};

fn pair_diff(old: &(i32, i32), new: &(i32, i32)) -> SubNodeSet {
    let first: SubNodeSet = if old.0 != new.0 { SubNode::value(0).into() } else { SubNodeSet::EMPTY };
    if old.1 != new.1 { first.with(SubNode::value(1)) } else { first }
}

/// Two writers in two scopes change one sub-node each of a pair: whichever commits or releases first,
/// each sub-node's reader runs once, on the latest value of its sub-node (spec §7.2, §7.6).
#[test]
fn racing_writes_to_two_sub_nodes_run_each_reader_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = Default::default();
        let (pair, first, second): (SourceHandle<(i32, i32)>, DerivedHandle<i32>, DerivedHandle<i32>) =
            scope.batch(|| {
                let pair: SourceHandle<(i32, i32)> =
                    node!((0, 0), { __layer: |o: Options<(i32, i32)>| lithia_access::sub_nodes(o, 2, pair_diff) });
                let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
                let first: DerivedHandle<i32> = node!(
                    |pair| {
                        counts.0.fetch_add(1, Ordering::SeqCst);
                        pair.get().0
                    },
                    { __layer: |o: Options<i32>| lithia_access::reads(o, &[SubNode::value(0).into()]) },
                );
                let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
                let second: DerivedHandle<i32> = node!(
                    |pair| {
                        counts.1.fetch_add(1, Ordering::SeqCst);
                        pair.get().1
                    },
                    { __layer: |o: Options<i32>| lithia_access::reads(o, &[SubNode::value(1).into()]) },
                );
                (pair, first, second)
            });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let pair: SourceHandle<(i32, i32)> = pair.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| pair.update(|(a, b): &(i32, i32)| (*a, b + 1)));
            })
        };
        scope.flush_batch(|| pair.update(|(a, b): &(i32, i32)| (a + 1, *b)));
        other.join().unwrap();
        scope.flush();
        while !(model::quiet(&first) && model::quiet(&second)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!((*first.get(), *second.get()), (1, 1));
        let counted: (usize, usize) = (runs.0.load(Ordering::SeqCst), runs.1.load(Ordering::SeqCst));
        assert_eq!(counted, (2, 2), "a first run each, then one run per change of its sub-node");
    });
}

/// Two writers race into the input of a derived node with two sub-nodes, whose releases reach every child:
/// each sub-node's reader filters them, and runs once per change of its sub-node (spec §7.6, Filtered releases).
#[test]
fn racing_writes_into_a_derived_node_with_sub_nodes_run_each_reader_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = Default::default();
        let (input, first, second): (SourceHandle<(i32, i32)>, DerivedHandle<i32>, DerivedHandle<i32>) =
            scope.batch(|| {
                let input: SourceHandle<(i32, i32)> = node!((0, 0));
                let pair: DerivedHandle<(i32, i32)> = node!(
                    |input| *input.get(),
                    { __layer: |o: Options<(i32, i32)>| lithia_access::sub_nodes(o, 2, pair_diff) },
                );
                let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
                let first: DerivedHandle<i32> = node!(
                    |pair| {
                        counts.0.fetch_add(1, Ordering::SeqCst);
                        pair.get().0
                    },
                    { __layer: |o: Options<i32>| lithia_access::reads(o, &[SubNode::value(0).into()]) },
                );
                let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
                let second: DerivedHandle<i32> = node!(
                    |pair| {
                        counts.1.fetch_add(1, Ordering::SeqCst);
                        pair.get().1
                    },
                    { __layer: |o: Options<i32>| lithia_access::reads(o, &[SubNode::value(1).into()]) },
                );
                (input, first, second)
            });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let input: SourceHandle<(i32, i32)> = input.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| input.update(|(a, b): &(i32, i32)| (*a, b + 1)));
            })
        };
        scope.flush_batch(|| input.update(|(a, b): &(i32, i32)| (a + 1, *b)));
        other.join().unwrap();
        scope.flush();
        while !(model::quiet(&first) && model::quiet(&second)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!((*first.get(), *second.get()), (1, 1));
        let counted: (usize, usize) = (runs.0.load(Ordering::SeqCst), runs.1.load(Ordering::SeqCst));
        assert_eq!(counted, (2, 2), "a first run each, then one run per change of its sub-node");
    });
}

/// A write on another thread races the success of a node rerunning after a failure: whichever lands first, the readers
/// of its state and its error end on what it holds (spec §3.4, §7.6).
#[test]
fn an_error_kept_while_pending_ends_stabilized_as_the_node_holds_it() {
    // Rerunning, the node is `Pending` with its error kept, and that is stabilized for its readers; its success clears
    // the error while the stabilized state may stay `Pending`, as the next run's is.
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (input, cell, seen): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<(State, bool)>) =
            scope.batch(|| {
                let input: SourceHandle<u32> = node!(0);
                // Divides by zero, failing the node, while its input is zero.
                let cell: DerivedHandle<u32> = node!(async |input| {
                    let value: u32 = 100 / *input.get();
                    SuspendOnce(false).await;
                    value
                });
                let seen: DerivedHandle<(State, bool)> = node!(
                    |cell.node.state() as state, cell.node.error() as error| (*state.get(), error.get().is_some()),
                    { init: (State::Pending, false) },
                );
                (input, cell, seen)
            });
        scope.settle(&input);
        assert_eq!(*seen.get(), (State::Failed, true));
        scope.batch(|| input.set(1));
        let other: loom::thread::JoinHandle<()> = {
            let input: SourceHandle<u32> = input.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| input.set(4));
            })
        };
        scope.settle(&input);
        other.join().unwrap();
        while !(model::quiet(&cell) && model::quiet(&seen)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!(*seen.get(), (*cell.node.state().get(), cell.node.error().get().is_some()));
        assert_eq!((*seen.get(), *cell.get()), ((State::Ready, false), 25));
    });
}
