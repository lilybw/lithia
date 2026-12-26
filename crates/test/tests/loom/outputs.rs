// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: a reader settles on whole runs, writes to different outputs race as sub-nodes do, and a reader reads
//! its host-node's stabilized state (spec §3.7, §7.6).

use super::*;
use loom::sync::atomic::AtomicUsize;

/// Two writers race on the input of a node with two outputs: a reader of both may run on part of an
/// item while it publishes, but its last run sees the last run whole (spec §3.7 rule 2).
#[test]
fn a_reader_of_two_outputs_settles_on_a_whole_run() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, reader): (SourceHandle<i32>, DerivedHandle<(i32, i32)>) = scope.batch(|| {
            let n: SourceHandle<i32> = node!(0);
            let b = node!(|n| (low, also) { emit { low: *n.get(), also: *n.get() } });
            let reader: DerivedHandle<(i32, i32)> = node!(|b.low, b.also| (*b.low.get(), *b.also.get()));
            (n, reader)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let n: SourceHandle<i32> = n.clone();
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
        assert!(reader.node.state().get() == State::Ready);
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
        let (s, first, second): (_, DerivedHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s = node!((x { init: 0i32 }, y { init: 0i32 }) { emit { x: 0, y: 0 } });
            let counts: Arc<(AtomicUsize, AtomicUsize)> = runs.clone();
            let first: DerivedHandle<i32> = node!(|s.x| {
                counts.0.fetch_add(1, Ordering::SeqCst);
                *s.x.get()
            });
            let counts: Arc<(AtomicUsize, AtomicUsize)> = runs.clone();
            let second: DerivedHandle<i32> = node!(|s.y| {
                counts.1.fetch_add(1, Ordering::SeqCst);
                *s.y.get()
            });
            (s, first, second)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let y: SourceHandle<i32> = s.y.clone();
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

/// A write to a feed's output races the body's emits, at a first poll that suspends with an emit and at its end: the
/// later commit is kept, the body is not stopped, and the reader settles on the output's value (spec §3.7 rules 2, 4).
#[test]
fn a_write_to_an_output_races_its_feeds_emits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let ended: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let (x, reader): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let ends: Arc<AtomicBool> = ended.clone();
            let fed = node!((x { init: 0i32 }) async move {
                emit { x: 1 };
                SuspendOnce(false).await;
                emit { x: 2 };
                ends.store(true, Ordering::SeqCst);
            });
            let reader: DerivedHandle<i32> = node!(|fed.x| *fed.x.get());
            (fed.x.clone(), reader)
        });
        let other: loom::thread::JoinHandle<()> = {
            let x: SourceHandle<i32> = x.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| x.set(3));
            })
        };
        scope.settle(&x);
        other.join().unwrap();
        scope.flush();
        scope.settle(&reader);
        let last: i32 = *x.get();
        assert!(last == 2 || last == 3, "the body's last emit or the write, whichever committed later: {last}");
        assert_eq!(*reader.get(), last);
        assert!(x.node.state().get() == State::Ready);
        assert!(ended.load(Ordering::SeqCst), "the write stopped the body");
    });
}

/// Two writers race a failing and a recovering input of a host-node: whichever lands last, the reader
/// of its output's state reads the state the node ends with, stabilized through the state stamp (spec §7.6).
#[test]
fn a_reader_of_an_outputs_state_reads_its_hosts_stabilized_state() {
    // The reader meets the second run between its start and its failure only at the fourth preemption.
    check_with_preemptions(4, || {
        let scope: ModelScope = ModelScope::new();
        let (n, out, stabilized): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<bool>) = scope.batch(|| {
            let n: SourceHandle<i32> = node!(0);
            // An odd input divides by zero: the node fails, and recovers at the next even one.
            let b = node!(|n| (value) { emit { value: 1 / (*n.get() % 2 - 1) } });
            let out: DerivedHandle<i32> = b.value.clone();
            let stabilized: DerivedHandle<bool> = node!(|b.value, b.value.node.state()| {
                let _: i32 = *b.value.get();
                b.value.node.state().get() == State::Failed
            });
            (n, out, stabilized)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let n: SourceHandle<i32> = n.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| n.set(1));
            })
        };
        scope.flush_batch(|| n.set(2));
        other.join().unwrap();
        scope.flush();
        while !(model::quiet(&out) && model::quiet(&stabilized)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        let failed: bool = out.node.state().get() == State::Failed;
        assert_eq!(failed, *n.get() == 1);
        assert_eq!(*stabilized.get(), failed, "the reader was stabilized on a state the node no longer has");
    });
}

/// A run that reads a write of an output as it lands publishes under a newer stamp than the write's,
/// and the equal rerun still releases the end of the chain (spec §7.2 Settling unchanged, §11.4 step 5).
#[test]
fn a_write_to_an_output_read_as_it_lands_reaches_the_end_of_the_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        // Set until the first runs are done, so they do not wait.
        let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
        let (x, d): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s = node!((x { init: 0i32 }) { emit { x: 0 } });
            let started: Arc<AtomicBool> = started.clone();
            let c: DerivedHandle<i32> = node!(|s.x| {
                // The run for `x = 1`, the first since the mark was cleared, waits to read `x = 2`.
                if !started.swap(true, Ordering::SeqCst) {
                    while *s.x.get() != 2 {
                        loom::thread::yield_now();
                    }
                }
                *s.x.get() * 2
            });
            let d: DerivedHandle<i32> = node!(|c| *c.get() + 1);
            (s.x.clone(), d)
        });
        scope.flush();
        // Cleared for the run the first write starts.
        started.store(false, Ordering::SeqCst);
        let other: loom::thread::JoinHandle<()> = {
            let (x, d, started): (SourceHandle<i32>, DerivedHandle<i32>, Arc<AtomicBool>) =
                (x.clone(), d.clone(), started.clone());
            loom::thread::spawn(move || {
                // Written once that run has started.
                ModelScope::new().flush_batch(|| {
                    wait_for(&started);
                    x.set(2);
                });
                assert_eq!(*d.get(), 5, "flush returned before the chain's end saw the run that read x = 2");
            })
        };
        scope.flush_batch(|| x.set(1));
        other.join().unwrap();
        assert_eq!(*d.get(), 5);
    });
}
