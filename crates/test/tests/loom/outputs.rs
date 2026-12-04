// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: a run's emits publish as one item, and writes to different outputs race as ports do (spec §3.7).

use super::*;
use loom::sync::atomic::AtomicUsize;

/// Two writers race on the input of a node with two outputs: a reader of both never sees one output
/// of a run without the other, and settles on the last run (spec §3.7 rule 2).
#[test]
fn a_reader_of_two_outputs_never_sees_half_a_run() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, reader): (SourceNode<i32>, DerivedNode<(i32, i32)>) = scope.batch(|| {
            let n: SourceNode<i32> = node!(0);
            let b = node!(|n| (low, also) { emit { low: *n.get(), also: *n.get() } });
            let reader: DerivedNode<(i32, i32)> = node!(|b.low, b.also| {
                let pair: (i32, i32) = (*b.low.get(), *b.also.get());
                assert_eq!(pair.0, pair.1, "half a run");
                pair
            });
            (n, reader)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let n: SourceNode<i32> = n.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| n.update(|v: &i32| v + 1));
            })
        };
        scope.flush_batch(|| n.update(|v: &i32| v + 10));
        other.join().unwrap();
        scope.flush();
        while !model::quiet(&reader) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert!(matches!(lithia::status(&reader), Status::Ready));
        assert_eq!(*reader.get(), (11, 11));
    });
}

/// Two writers set different outputs of one source node: each output's reader runs once, on its
/// output's latest value, and a write to one never reruns the other's reader (spec §3.7 rules 1, 4).
#[test]
fn racing_writes_to_two_outputs_run_each_reader_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: Arc<(AtomicUsize, AtomicUsize)> = Default::default();
        let (s, first, second): (_, DerivedNode<i32>, DerivedNode<i32>) = scope.batch(|| {
            let s = node!((x { init: 0i32 }, y { init: 0i32 }) { emit { x: 0, y: 0 } });
            let counts: Arc<(AtomicUsize, AtomicUsize)> = runs.clone();
            let first: DerivedNode<i32> = node!(|s.x| {
                counts.0.fetch_add(1, Ordering::SeqCst);
                *s.x.get()
            });
            let counts: Arc<(AtomicUsize, AtomicUsize)> = runs.clone();
            let second: DerivedNode<i32> = node!(|s.y| {
                counts.1.fetch_add(1, Ordering::SeqCst);
                *s.y.get()
            });
            (s, first, second)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let y: SourceNode<i32> = s.y.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| y.set(2));
            })
        };
        scope.flush_batch(|| s.x.set(1));
        other.join().unwrap();
        scope.flush();
        while !(model::quiet(&first) && model::quiet(&second)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!((*first.get(), *second.get()), (1, 2));
        let counted: (usize, usize) = (runs.0.load(Ordering::SeqCst), runs.1.load(Ordering::SeqCst));
        assert_eq!(counted, (2, 2), "a first run each, then one run per write of its output");
    });
}
