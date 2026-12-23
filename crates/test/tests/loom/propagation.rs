// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Writes, runs and epochs racing each other (spec §7, §8).

use super::*;

/// Two scopes write the two inputs of one join concurrently: each settles, and once both have,
/// the join matches its inputs (eventual consistency between concurrent epochs, spec §8).
#[test]
fn concurrent_outside_writes_converge() {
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
                scope.batch(|| b.set(20));
                scope.flush();
            })
        };
        scope.batch(|| a.set(1));
        scope.flush();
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

/// A write lands while a run of its child is in flight: the run either saw it or is
/// superseded, so the child never ends on a stale value (clock rules, spec §11.4 step 5).
#[test]
fn a_write_during_a_run_is_never_lost() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, doubled): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let doubled: DerivedHandle<i32> = node!(|a| *a.get() * 2);
                (a, doubled)
            });
            scope.batch(|| a.set(2));
            scope.flush();
            assert_eq!(*doubled.get(), 4);
            assert!(model::quiet(&a));
        });
    });
}

/// A chain runs on the fast path on the worker while a second write frames it again: whichever
/// run a write supersedes, every node ends on the last value (spec §11.4, step 4).
#[test]
fn an_inline_chain_races_a_second_write() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, m1, m2): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let m1: DerivedHandle<i32> = node!(|a| *a.get() + 1);
                let m2: DerivedHandle<i32> = node!(|m1| *m1.get() * 10);
                (a, m1, m2)
            });
            scope.batch(|| a.set(2));
            scope.batch(|| a.set(3));
            scope.flush();
            assert_eq!(*m1.get(), 4);
            assert_eq!(*m2.get(), 40);
            assert!(model::quiet(&m2));
        });
    });
}

/// Two runs serving one epoch write one source on two threads: the source's region waits on one
/// release per write, so every node below settles (found by TLC, `docs/tla`).
#[test]
fn two_runs_write_one_source_in_one_epoch() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, f): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(0);
                let t: SourceHandle<i32> = node!(0, { no_equals }); // both writes must change it
                let _b: DerivedHandle<()> = node!(|a| t.set(*a.get()));
                let _c: DerivedHandle<()> = node!(|a| t.set(*a.get()));
                let d: DerivedHandle<i32> = node!(|t| *t.get() + 1);
                let f: DerivedHandle<i32> = node!(|d| *d.get() * 10);
                (a, f)
            });
            scope.flush();
            scope.batch(|| a.set(1));
            scope.flush();
            assert_eq!(*f.get(), 20);
            assert!(model::quiet(&a));
        });
    });
}

/// A run published its value before it was superseded, and its successor computes an equal one:
/// the published change still reaches the children (found by TLC, `docs/tla`).
#[test]
fn a_change_published_before_a_supersede_reaches_the_children() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, c): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(0);
                let b: DerivedHandle<i32> = node!(|a| *a.get() % 2, { equals: lithia::eq });
                let c: DerivedHandle<i32> = node!(|b| *b.get() + 100);
                (a, c)
            });
            scope.flush();
            scope.batch(|| a.set(1));
            scope.batch(|| a.set(3));
            scope.flush();
            assert_eq!(*c.get(), 101);
            assert!(model::quiet(&a));
        });
    });
}

/// A synchronous generator's items each propagate; its child ends on the last one.
#[test]
fn a_generator_child_ends_on_the_last_item() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (tick, last, _log): (DerivedHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
                let count_to: SourceHandle<u32> = node!(2);
                let tick: DerivedHandle<u32> = node!(|count_to| {
                    for i in 1..=*count_to.get() {
                        yield i;
                    }
                });
                let last: SourceHandle<u32> = node!(0);
                let log: DerivedHandle<()> = node!(|tick| last.set(*tick.get()));
                (tick, last, log)
            });
            scope.flush();
            assert_eq!((*tick.get(), *last.get()), (2, 2));
            assert!(model::quiet(&tick));
        });
    });
}

/// Writes land while an async run is suspended: one may supersede it, and a later one waits for
/// the replacement's item instead of superseding it again. The node ends on the last input.
#[test]
fn a_replacement_run_is_not_replaced_before_its_item() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (input, slow): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
                let input: SourceHandle<u32> = node!(0);
                let slow: DerivedHandle<u32> = node!(async |input| {
                    let value: u32 = *input.get();
                    SuspendOnce(false).await;
                    value * 10
                });
                (input, slow)
            });
            scope.batch(|| input.set(1));
            scope.batch(|| input.set(2));
            scope.settle(&slow);
            assert_eq!(*slow.get(), 20);
        });
    });
}

/// A writer cut on its own write reruns once the epoch has settled, wherever its runs land: it
/// ends on the settled value and writes nothing more (spec §7.4).
#[test]
fn a_cut_writer_reruns_after_its_epoch() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, over): (SourceHandle<i32>, DerivedHandle<bool>) = scope.batch(|| {
                let x: SourceHandle<i32> = node!(0);
                let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
                let over: DerivedHandle<bool> = node!(|doubled| {
                    let over: bool = *doubled.get() > 20;
                    if over {
                        x.set(10);
                    }
                    over
                });
                (x, over)
            });
            scope.flush();
            scope.batch(|| x.set(15));
            scope.flush();
            assert_eq!((*x.get(), *over.get()), (10, false));
            assert!(model::quiet(&x));
        });
    });
}

/// Two threads reflow one derived node at once: each epoch settles, as a seed's entry waits for its
/// children to be framed before any run may take it (spec §7.2, Framing).
// The first seed opens its entry and frames the child after unlocking; the second delivery's
// evaluation of the node may decide both entries, and its run release the child, in between.
#[test]
fn concurrent_reflows_of_one_node_settle() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, child): (DerivedHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s: SourceHandle<i32> = node!(1);
            let n: DerivedHandle<i32> = node!(|s| *s.get());
            let child: DerivedHandle<i32> = node!(|n| *n.get() + 1);
            (n, child)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<bool> = {
            let n: DerivedHandle<i32> = n.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| lithia::reflow(&n));
                scope.settled()
            })
        };
        scope.batch(|| lithia::reflow(&n));
        let other_settled: bool = other.join().unwrap();
        while model::run_one() {}
        assert!(other_settled && scope.settled(), "an epoch's child waits on a release that went before it was framed");
        assert!(model::quiet(&child));
        assert_eq!(*child.get(), 2);
    });
}

/// Two threads write one source at once: a `batches: WHOLE` join of its two paths holds its runs
/// while an epoch is on its way to it, and ends on the final value.
#[test]
fn a_whole_batches_join_converges_under_concurrent_writes() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: std::sync::Arc<std::sync::Mutex<Vec<(i32, i32)>>> = Default::default();
        let (s, join): (SourceHandle<i32>, DerivedHandle<()>) = scope.batch(|| {
            let s: SourceHandle<i32> = node!(0);
            let ones: DerivedHandle<i32> = node!(|s| *s.get());
            let tens: DerivedHandle<i32> = node!(|s| *s.get() * 10);
            let join: DerivedHandle<()> = node!(
                |ones, tens| {
                    let pair: (i32, i32) = (*ones.get(), *tens.get());
                    seen.lock().unwrap().push(pair);
                },
                { batches: WHOLE },
            );
            (s, join)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let s: SourceHandle<i32> = s.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.batch(|| s.set(2));
                scope.flush();
            })
        };
        scope.batch(|| s.set(1));
        scope.flush();
        other.join().unwrap();
        while !model::quiet(&join) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        let reads: Vec<(i32, i32)> = seen.lock().unwrap().clone();
        let last: (i32, i32) = *reads.last().unwrap();
        assert_eq!(last, (*s.get(), *s.get() * 10), "{reads:?}");
    });
}

/// Where a comparator finds the node it compares for, once the node exists.
type Own<N> = std::sync::Arc<std::sync::Mutex<Option<N>>>;

/// Comparators read the nodes they compare for, on a write and on a run's item: a value cell's lock
/// is held only for a clone or a swap, never while user code runs (spec §11.4 step 1).
#[test]
fn a_comparator_reads_its_own_node() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let own_s: Own<SourceHandle<i32>> = Default::default();
        let own_d: Own<DerivedHandle<i32>> = Default::default();
        let (s, d): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let slot: Own<SourceHandle<i32>> = own_s.clone();
            let s: SourceHandle<i32> = node!(
                0,
                {
                    equals: move |_: &i32, new: &i32| {
                        slot.lock().unwrap().as_ref().is_some_and(|s: &SourceHandle<i32>| *s.get() == *new)
                    },
                },
            );
            let slot: Own<DerivedHandle<i32>> = own_d.clone();
            let d: DerivedHandle<i32> = node!(
                |s| *s.get() / 2,
                {
                    equals: move |_: &i32, new: &i32| {
                        slot.lock().unwrap().as_ref().is_some_and(|d: &DerivedHandle<i32>| *d.get() == *new)
                    },
                },
            );
            (s, d)
        });
        *own_s.lock().unwrap() = Some(s.clone());
        *own_d.lock().unwrap() = Some(d.clone());
        scope.flush();
        // `d`'s item equals its value; then `s`'s write equals its own.
        scope.batch(|| s.set(1));
        scope.flush();
        scope.batch(|| s.set(1));
        scope.batch(|| s.set(4));
        scope.flush();
        assert_eq!((*s.get(), *d.get()), (4, 2));
        // The slots hold the nodes whose comparators hold them.
        own_s.lock().unwrap().take();
        own_d.lock().unwrap().take();
        assert!(model::quiet(&d));
    });
}
