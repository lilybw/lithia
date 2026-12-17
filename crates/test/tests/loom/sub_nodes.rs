// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: writes to different sub-nodes of one node, racing, rerun each one's readers once (spec §7.6).

use super::*;
lithia::__lita_access!("5db57a4c");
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
        let (pair, first, second): (SourceNode<(i32, i32)>, DerivedNode<i32>, DerivedNode<i32>) = scope.batch(|| {
            let pair: SourceNode<(i32, i32)> =
                node!((0, 0), { __layer: |o: Options<(i32, i32)>| lithia_access::sub_nodes(o, 2, pair_diff) });
            let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
            let first: DerivedNode<i32> = node!(
                |pair| {
                    counts.0.fetch_add(1, Ordering::SeqCst);
                    pair.get().0
                },
                { __layer: |o: Options<i32>| lithia_access::reads(o, &[SubNode::value(0).into()]) },
            );
            let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
            let second: DerivedNode<i32> = node!(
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
            let pair: SourceNode<(i32, i32)> = pair.clone();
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
        let (input, first, second): (SourceNode<(i32, i32)>, DerivedNode<i32>, DerivedNode<i32>) = scope.batch(|| {
            let input: SourceNode<(i32, i32)> = node!((0, 0));
            let pair: DerivedNode<(i32, i32)> = node!(
                |input| *input.get(),
                { __layer: |o: Options<(i32, i32)>| lithia_access::sub_nodes(o, 2, pair_diff) },
            );
            let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
            let first: DerivedNode<i32> = node!(
                |pair| {
                    counts.0.fetch_add(1, Ordering::SeqCst);
                    pair.get().0
                },
                { __layer: |o: Options<i32>| lithia_access::reads(o, &[SubNode::value(0).into()]) },
            );
            let counts: Arc<(loom::sync::atomic::AtomicUsize, loom::sync::atomic::AtomicUsize)> = runs.clone();
            let second: DerivedNode<i32> = node!(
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
            let input: SourceNode<(i32, i32)> = input.clone();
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
