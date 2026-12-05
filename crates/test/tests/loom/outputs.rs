// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: a reader settles on whole runs, and writes to different outputs race as ports do (spec §3.7).

use super::*;
use loom::sync::atomic::AtomicUsize;

/// Two writers race on the input of a node with two outputs: a reader of both may run on part of an
/// item while it publishes, but its last run sees the last run whole (spec §3.7 rule 2).
#[test]
fn a_reader_of_two_outputs_settles_on_a_whole_run() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, reader): (SourceNode<i32>, DerivedNode<(i32, i32)>) = scope.batch(|| {
            let n: SourceNode<i32> = node!(0);
            let b = node!(|n| (low, also) { emit { low: *n.get(), also: *n.get() } });
            let reader: DerivedNode<(i32, i32)> = node!(|b.low, b.also| (*b.low.get(), *b.also.get()));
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

/// A write to a feed's output races the body's emits, at a first poll that suspends with an emit and
/// at the body's end: the later commit is kept, the body is never stopped, and the output's reader
/// settles on the output's value (spec §3.7 rules 2 and 4).
#[test]
fn a_write_to_an_output_races_its_feeds_emits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let ended: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let (x, reader): (SourceNode<i32>, DerivedNode<i32>) = scope.batch(|| {
            let ends: Arc<AtomicBool> = ended.clone();
            let fed = node!((x { init: 0i32 }) async move {
                emit { x: 1 };
                SuspendOnce(false).await;
                emit { x: 2 };
                ends.store(true, Ordering::SeqCst);
            });
            let reader: DerivedNode<i32> = node!(|fed.x| *fed.x.get());
            (fed.x.clone(), reader)
        });
        let other: loom::thread::JoinHandle<()> = {
            let x: SourceNode<i32> = x.clone();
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
        assert!(matches!(lithia::status(&x), Status::Ready));
        assert!(ended.load(Ordering::SeqCst), "the write stopped the body");
    });
}

/// A stream subscribes to a source output while a write of it lands: it reads the written value as
/// its first, or is woken for it, so its last value is the write's (spec §3.7 rule 1, §3.6).
#[test]
fn a_stream_of_an_output_sees_a_write_that_races_its_subscription() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let x: SourceNode<i32> = scope.batch(|| {
            let s = node!((x { init: 0i32 }) { emit { x: 0 } });
            s.x.clone()
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let x: SourceNode<i32> = x.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| x.set(1));
            })
        };
        let mut stream: lithia::Changes<i32> = x.changes();
        let mut cx: std::task::Context<'_> = std::task::Context::from_waker(std::task::Waker::noop());
        let mut next = || -> Option<i32> {
            match std::pin::pin!(stream.next()).poll(&mut cx) {
                std::task::Poll::Ready(value) => Some(*value.expect("the output lives")),
                std::task::Poll::Pending => None,
            }
        };
        let first: i32 = next().expect("a stream yields the current value first");
        other.join().unwrap();
        let last: i32 = next().unwrap_or(first);
        assert_eq!(last, 1, "the stream missed the write");
        drop(stream);
        scope.flush();
    });
}
