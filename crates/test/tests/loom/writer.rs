// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A writer waiting in `flush` runs what its write readies (spec §11.4, step 4).

use super::*;

/// The writer runs its chain itself and finds its scope settled when it is done.
#[test]
fn a_writer_runs_its_own_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, c): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let a: SourceHandle<i32> = node!(1);
            let b: DerivedHandle<i32> = node!(|a| *a.get() + 1);
            let c: DerivedHandle<i32> = node!(|b| *b.get() * 10);
            (a, c)
        });
        scope.flush();
        scope.flush_batch(|| a.set(2));
        assert_eq!(*c.get(), 30);
        assert!(model::quiet(&a));
    });
}

/// The writer's run of a node races a worker's run of it for an earlier write of the same scope:
/// one run at a time, and the node ends on the last write (spec §7.3, §11.4 step 5).
#[test]
fn a_writer_runs_beside_a_worker() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, doubled): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let doubled: DerivedHandle<i32> = node!(|a| *a.get() * 2);
                (a, doubled)
            });
            scope.flush();
            scope.batch(|| a.set(2));
            scope.flush_batch(|| a.set(3));
            assert_eq!(*doubled.get(), 6);
            assert!(model::quiet(&a));
        });
    });
}

/// A writer keeps both siblings its write readies beside a worker, each ending on the last write
/// (spec §7.3, §11.4 step 4).
// The writer holds them once it has yielded, while a worker runs them for an earlier write of the same
// scope: one run of each at a time.
#[test]
fn a_writer_keeps_both_siblings_beside_a_worker() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, left, right): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let left: DerivedHandle<i32> = node!(|a| *a.get() + 1);
                let right: DerivedHandle<i32> = node!(|a| *a.get() * 10);
                (a, left, right)
            });
            scope.flush();
            scope.batch(|| a.set(2));
            scope.flush_batch(|| a.set(3));
            assert_eq!((*left.get(), *right.get()), (4, 30));
            assert!(model::quiet(&a));
        });
    });
}

/// Two writers in two scopes each write one input of a join and run what that readies: each
/// settles, and once both have, the join matches its inputs (spec §8).
#[test]
fn two_writers_run_one_join() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b, sum): (SourceHandle<i32>, SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let a: SourceHandle<i32> = node!(0);
            let b: SourceHandle<i32> = node!(0);
            let sum: DerivedHandle<i32> = node!(|a, b| *a.get() + *b.get());
            (a, b, sum)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let b: SourceHandle<i32> = b.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| b.set(20));
            })
        };
        scope.flush_batch(|| a.set(1));
        other.join().unwrap();
        scope.flush();
        while !model::quiet(&sum) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!(*sum.get(), 21);
    });
}

/// The first of two writers' `flush` waits for the end of a chain to run on the second write's value
/// (spec §7.2, Releasing).
// The second write's run of the middle node starts after the first write, whose own release reaches
// that node only once that run has read it, and maybe released and ended.
#[test]
fn a_change_absorbed_by_a_released_run_reaches_the_end_of_the_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let read: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let (s, d): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s: SourceHandle<i32> = node!(0);
            let read: Arc<AtomicBool> = read.clone();
            let c: DerivedHandle<i32> = node!(|s| {
                let value: i32 = *s.get() * 2;
                if value == 2 {
                    read.store(true, Ordering::SeqCst);
                }
                value
            });
            let d: DerivedHandle<i32> = node!(|c| *c.get() + 1);
            (s, d)
        });
        scope.flush();
        let written: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let other: loom::thread::JoinHandle<()> = {
            let (s, d, written): (SourceHandle<i32>, DerivedHandle<i32>, Arc<AtomicBool>) =
                (s.clone(), d.clone(), written.clone());
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                // Committed at once, delivered only once the run for the later `s = 1` has read it.
                scope.flush_batch(|| {
                    s.set(2);
                    written.store(true, Ordering::SeqCst);
                    wait_for(&read);
                });
                assert_eq!(*d.get(), 3, "flush returned before the chain's end saw the run that absorbed s = 2");
            })
        };
        scope.flush_batch(|| {
            wait_for(&written);
            s.set(1);
        });
        other.join().unwrap();
        assert_eq!(*d.get(), 3);
    });
}

/// An equal rerun still releases the end of a chain a run read before it started (spec §7.2, Settling unchanged).
// The run of the middle node starts before the write and reads it; the write's own run then computes
// an equal value, and releases the end with the node's version, which the end has not run on yet.
#[test]
fn a_change_read_after_its_run_started_reaches_the_end_of_the_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        // Set until the first runs are done, so they do not wait.
        let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
        let written: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let read: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let (s, d): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s: SourceHandle<i32> = node!(0);
            let (started, written, read): (Arc<AtomicBool>, Arc<AtomicBool>, Arc<AtomicBool>) =
                (started.clone(), written.clone(), read.clone());
            let c: DerivedHandle<i32> = node!(|s| {
                // The run for `s = 1`, the first since the mark was cleared, reads its source only
                // once `s = 2` is committed.
                let first: bool = !started.swap(true, Ordering::SeqCst);
                if first {
                    wait_for(written);
                }
                let value: i32 = *s.get() * 2;
                if first {
                    read.store(true, Ordering::SeqCst);
                }
                value
            });
            let d: DerivedHandle<i32> = node!(|c| *c.get() + 1);
            (s, d)
        });
        scope.flush();
        // Cleared for the run the first write starts.
        started.store(false, Ordering::SeqCst);
        let other: loom::thread::JoinHandle<()> = {
            let (s, d, started, written, read): (
                SourceHandle<i32>,
                DerivedHandle<i32>,
                Arc<AtomicBool>,
                Arc<AtomicBool>,
                Arc<AtomicBool>,
            ) = (s.clone(), d.clone(), started.clone(), written.clone(), read.clone());
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                // Committed once that run has started, delivered once it has read it.
                scope.flush_batch(|| {
                    wait_for(&started);
                    s.set(2);
                    written.store(true, Ordering::SeqCst);
                    wait_for(&read);
                });
                assert_eq!(*d.get(), 5, "flush returned before the chain's end saw the run that read s = 2");
            })
        };
        scope.flush_batch(|| s.set(1));
        other.join().unwrap();
        assert_eq!(*d.get(), 5);
    });
}

/// A framed entry whose change a superseded run read joins the handover, so its `flush` waits (spec
/// §7.2, Settling unchanged).
// A run of a join reads a write still pending in another scope and a third write supersedes it; the
// entry joins the handover the run left, and the successor releases it.
#[test]
fn a_change_absorbed_by_a_superseded_run_waits_for_its_successor() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let superseded: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let runs: Arc<loom::sync::atomic::AtomicUsize> = Arc::new(loom::sync::atomic::AtomicUsize::new(0));
        let (x, y, joined): (SourceHandle<i32>, SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let x: SourceHandle<i32> = node!(1);
            let y: SourceHandle<i32> = node!(0);
            let (started, superseded): (Arc<AtomicBool>, Arc<AtomicBool>) = (started.clone(), superseded.clone());
            let joined: DerivedHandle<i32> = node!(|x, y| {
                let value: i32 = *x.get() + *y.get() * 10;
                // The run for `y = 1` waits, in flight, until `y = 2` has superseded it.
                if runs.fetch_add(1, Ordering::SeqCst) == 1 {
                    started.store(true, Ordering::SeqCst);
                    wait_for(superseded);
                }
                value
            });
            (x, y, joined)
        });
        scope.flush();
        let written: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let other: loom::thread::JoinHandle<()> = {
            let (y, written): (SourceHandle<i32>, Arc<AtomicBool>) = (y.clone(), written.clone());
            loom::thread::spawn(move || {
                wait_for(&written);
                ModelScope::new().flush_batch(|| y.set(1));
            })
        };
        // `x = 4` is visible to the run for `y = 1`, but its batch is delivered only once `y = 2`,
        // delivered in a scope of its own, has superseded that run.
        scope.flush_batch(|| {
            x.set(4);
            written.store(true, Ordering::SeqCst);
            wait_for(&started);
            ModelScope::new().batch(|| y.set(2));
            superseded.store(true, Ordering::SeqCst);
        });
        assert_eq!(*joined.get() % 10, 4, "flush returned before a value that includes x = 4");
        other.join().unwrap();
    });
}

/// A run that reads a write as its value lands publishes under a newer stamp, and the equal rerun
/// still releases the end of the chain (spec §6.4, §7.2 Settling unchanged).
// The write's commit takes its stamp only after the value is in the cell, under the cell's lock.
#[test]
fn a_change_read_as_it_lands_reaches_the_end_of_the_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        // Set until the first runs are done, so they do not wait.
        let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
        let (s, d): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s: SourceHandle<i32> = node!(0);
            let started: Arc<AtomicBool> = started.clone();
            let c: DerivedHandle<i32> = node!(|s| {
                // The run for `s = 1`, the first since the mark was cleared, waits to read `s = 2`.
                if !started.swap(true, Ordering::SeqCst) {
                    while *s.get() != 2 {
                        loom::thread::yield_now();
                    }
                }
                *s.get() * 2
            });
            let d: DerivedHandle<i32> = node!(|c| *c.get() + 1);
            (s, d)
        });
        scope.flush();
        // Cleared for the run the first write starts.
        started.store(false, Ordering::SeqCst);
        let other: loom::thread::JoinHandle<()> = {
            let (s, d, started): (SourceHandle<i32>, DerivedHandle<i32>, Arc<AtomicBool>) =
                (s.clone(), d.clone(), started.clone());
            loom::thread::spawn(move || {
                // Written once that run has started.
                ModelScope::new().flush_batch(|| {
                    wait_for(&started);
                    s.set(2);
                });
                assert_eq!(*d.get(), 5, "flush returned before the chain's end saw the run that read s = 2");
            })
        };
        scope.flush_batch(|| s.set(1));
        other.join().unwrap();
        assert_eq!(*d.get(), 5);
    });
}
