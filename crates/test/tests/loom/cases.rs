// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The validation cases of spec §13 that race a worker. A model of a write cycle ends it by `dispose` (spec §10.1).

use super::*;

#[test]
fn case_a_nested_creation() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (array, callcount, _expansion): (
                SourceHandle<Vec<SourceHandle<i32>>>,
                SourceHandle<i32>,
                DerivedHandle<()>,
            ) = scope.batch(|| {
                let array: SourceHandle<Vec<SourceHandle<i32>>> = node!(Vec::new());
                let callcount: SourceHandle<i32> = node!(0);
                let expansion: DerivedHandle<()> = node!(|array| {
                    callcount.update(|n: &i32| n + 1);
                    let c: SourceHandle<i32> = node!(42);
                    array.update(|old: &Vec<SourceHandle<i32>>| {
                        let mut v: Vec<SourceHandle<i32>> = old.clone();
                        v.push(c.clone());
                        v
                    });
                });
                array.set(Vec::new());
                (array, callcount, expansion)
            });
            scope.flush();
            assert_eq!(*callcount.get(), 1);
            assert_eq!(array.get().len(), 1);
            assert!(model::quiet(&array));
            lithia::dispose(&array);
        });
    });
}

#[test]
fn case_b_diamond() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, d, runs): (SourceHandle<i32>, DerivedHandle<i32>, SourceHandle<u32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let b: DerivedHandle<i32> = node!(|a| *a.get() + 1);
                let c: DerivedHandle<i32> = node!(|a| *a.get() * 10);
                let runs: SourceHandle<u32> = node!(0);
                let d: DerivedHandle<i32> = node!(|b, c| {
                    runs.update(|n: &u32| n + 1);
                    *b.get() + *c.get()
                });
                (a, d, runs)
            });
            scope.flush();
            assert_eq!((*d.get(), *runs.get()), (12, 1));
            scope.batch(|| a.set(2));
            scope.flush();
            assert_eq!((*d.get(), *runs.get()), (23, 2));
            assert!(model::quiet(&a));
        });
    });
}

#[test]
fn case_c_clamp_cycle() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, runs, _clamp): (SourceHandle<i32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
                let x: SourceHandle<i32> = node!(0);
                let runs: SourceHandle<u32> = node!(0);
                let clamp: DerivedHandle<()> = node!(|x| {
                    runs.update(|n: &u32| n + 1);
                    if *x.get() > 10 {
                        x.set(10);
                    }
                });
                x.set(15);
                (x, runs, clamp)
            });
            scope.flush();
            assert_eq!((*x.get(), *runs.get()), (10, 1));
            assert!(model::quiet(&x));
            lithia::dispose(&x);
        });
    });
}

#[test]
fn case_h_cycle_sibling() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, shown, _clamp): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<()>) = scope.batch(|| {
                let x: SourceHandle<i32> = node!(0);
                let clamp: DerivedHandle<()> = node!(|x| if *x.get() > 10 {
                    x.set(10);
                });
                let shown: DerivedHandle<i32> = node!(|x| *x.get());
                x.set(15);
                (x, shown, clamp)
            });
            scope.flush();
            assert_eq!(*shown.get(), 10);
            assert!(model::quiet(&x));
            lithia::dispose(&x);
        });
    });
}

#[test]
fn case_m_clamp_through_memo() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, doubled, _clamp): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<()>) = scope.batch(|| {
                let x: SourceHandle<i32> = node!(0);
                let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
                let clamp: DerivedHandle<()> = node!(|doubled| if *doubled.get() > 20 {
                    x.set(10);
                });
                x.set(15);
                (x, doubled, clamp)
            });
            scope.flush();
            assert_eq!((*x.get(), *doubled.get()), (10, 20));
            assert!(model::quiet(&x));
            lithia::dispose(&x);
        });
    });
}

/// `maker` creates `m` while `slow`, a sibling in the same propagation window, has an open entry or a run in
/// flight, in whichever order the model picks; the bodies wait on nothing (spec §11).
#[test]
fn case_n_created_mid_propagation() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (holder, m_runs, _slow, _maker): (
                SourceHandle<Option<DerivedHandle<i32>>>,
                SourceHandle<u32>,
                DerivedHandle<i32>,
                DerivedHandle<()>,
            ) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let slow: DerivedHandle<i32> = node!(|a| *a.get());
                let holder: SourceHandle<Option<DerivedHandle<i32>>> = node!(None);
                let m_runs: SourceHandle<u32> = node!(0);
                let maker: DerivedHandle<()> = node!(|a| {
                    let _ = a.get();
                    holder.set(Some(node!(|slow| {
                        m_runs.update(|n: &u32| n + 1);
                        *slow.get() + 1
                    })));
                });
                (holder, m_runs, slow, maker)
            });
            scope.flush();
            let m: DerivedHandle<i32> = (*holder.get()).clone().expect("set by maker");
            assert_eq!(*m.get(), 2);
            assert_eq!(*m_runs.get(), 1, "m's entry waited on slow's open entry or in-flight run, so m ran once");
            holder.set(None);
        });
    });
}

/// Case N under an unframed write: a run the write released creates a join of two nodes its wave
/// has yet to reach; the link frames the wave again, so the join runs once, on both new values.
#[test]
fn case_n_a_join_created_under_an_unframed_write() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let seen: std::sync::Arc<std::sync::Mutex<Vec<(i32, i32)>>> = Default::default();
            let (s, holder, _maker): (SourceHandle<i32>, SourceHandle<Option<DerivedHandle<()>>>, DerivedHandle<()>) =
                scope.batch(|| {
                    // Every node below `s` has one parent, so a write of `s` alone goes unframed.
                    let s: SourceHandle<i32> = node!(0);
                    let a: DerivedHandle<i32> = node!(|s| *s.get() + 1);
                    let b: DerivedHandle<i32> = node!(|a| *a.get() + 1);
                    let holder: SourceHandle<Option<DerivedHandle<()>>> = node!(None);
                    let maker: DerivedHandle<()> = node!(|s| {
                        if *s.get() > 0 {
                            holder.set(Some(node!(|a, b| {
                                // Read before locking: a std lock held across a loom switch would block the model.
                                let pair: (i32, i32) = (*a.get(), *b.get());
                                seen.lock().unwrap().push(pair);
                            })));
                        }
                    });
                    (s, holder, maker)
                });
            scope.flush();
            scope.batch(|| s.set(10));
            scope.flush();
            let runs: Vec<(i32, i32)> = seen.lock().unwrap().clone();
            assert_eq!(runs, vec![(11, 12)], "the join waits for both parents in the write's propagation window");
            holder.set(None);
        });
    });
}

/// A node an unframed write has yet to reach is not quiet (spec §7.2, Framing; §11.4 step 6).
// Also while a run that ended at its first poll still carries the release on, or a link frames the write again.
#[test]
fn a_node_an_unframed_write_has_yet_to_reach_is_not_quiet() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (s, c, holder, _maker): (
                SourceHandle<i32>,
                DerivedHandle<i32>,
                SourceHandle<Option<DerivedHandle<i32>>>,
                DerivedHandle<()>,
            ) = scope.batch(|| {
                // Every node below `s` has one parent, so a write of `s` alone goes unframed.
                let s: SourceHandle<i32> = node!(0);
                let a: DerivedHandle<i32> = node!(|s| *s.get() + 1);
                let b: DerivedHandle<i32> = node!(|a| *a.get() + 1);
                let c: DerivedHandle<i32> = node!(|b| *b.get() + 1);
                let holder: SourceHandle<Option<DerivedHandle<i32>>> = node!(None);
                // A run the write releases links a node under `a`, which frames the write again.
                let maker: DerivedHandle<()> = node!(|s| {
                    if *s.get() > 0 {
                        holder.set(Some(node!(|a| *a.get())));
                    }
                });
                (s, c, holder, maker)
            });
            scope.flush();
            scope.batch(|| s.set(10));
            while !model::quiet(&c) {
                loom::thread::yield_now();
            }
            assert_eq!(*c.get(), 13, "`c` was quiet before the write reached it");
            scope.flush();
            holder.set(None);
        });
    });
}

#[test]
fn case_p_unconditional_writeback() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, doubled, _back): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<()>) = scope.batch(|| {
                let x: SourceHandle<i32> = node!(0);
                let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
                let back: DerivedHandle<()> = node!(|doubled| x.set(*doubled.get() / 2 + 1));
                x.set(5);
                (x, doubled, back)
            });
            scope.flush();
            assert_eq!((*x.get(), *doubled.get()), (6, 12));
            assert!(model::quiet(&x));
            lithia::dispose(&x);
        });
    });
}

#[test]
fn case_r_equal_parent_stops_propagation() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, runs, _e): (SourceHandle<i32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let parity: DerivedHandle<i32> = node!(|a| *a.get() % 2, { equals: lithia::eq });
                let runs: SourceHandle<u32> = node!(0);
                let e: DerivedHandle<()> = node!(|parity| runs.update(|n: &u32| n + 1));
                (a, runs, e)
            });
            scope.flush();
            scope.batch(|| a.set(3));
            scope.flush();
            assert_eq!(*runs.get(), 1);
            assert!(model::quiet(&a));
        });
    });
}

#[test]
fn case_t_cut_writer_releases_children() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, y, shown, _clamp): (SourceHandle<i32>, SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<bool>) =
                scope.batch(|| {
                    let x: SourceHandle<i32> = node!(0);
                    let y: SourceHandle<i32> = node!(0);
                    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
                    let clamp: DerivedHandle<bool> = node!(|doubled| {
                        let over: bool = *doubled.get() > 20;
                        if over {
                            x.set(10);
                        }
                        over
                    });
                    let shown: DerivedHandle<i32> = node!(|clamp, y| *y.get());
                    x.set(15);
                    (x, y, shown, clamp)
                });
            scope.flush();
            scope.batch(|| y.set(1));
            scope.flush();
            assert_eq!(*shown.get(), 1);
            assert!(model::quiet(&x) && model::quiet(&y));
            lithia::dispose(&x);
        });
    });
}

#[test]
fn case_v_reflow() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, runs, _child): (SourceHandle<i32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1, { equals: lithia::eq });
                let runs: SourceHandle<u32> = node!(0);
                let child: DerivedHandle<()> = node!(|a| runs.update(|n: &u32| n + 1));
                (a, runs, child)
            });
            scope.flush();
            scope.batch(|| a.set(1));
            scope.flush();
            assert_eq!(*runs.get(), 1);
            scope.batch(|| lithia::reflow(&a));
            scope.flush();
            assert_eq!(*runs.get(), 2);
        });
    });
}

#[test]
fn case_w_reflow_from_its_own_body() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (me, tick, body_runs, child_runs, node, _child): (
                SourceHandle<Option<DerivedHandle<u32>>>,
                SourceHandle<u32>,
                SourceHandle<u32>,
                SourceHandle<u32>,
                DerivedHandle<u32>,
                DerivedHandle<()>,
            ) = scope.batch(|| {
                let me: SourceHandle<Option<DerivedHandle<u32>>> = node!(None);
                let tick: SourceHandle<u32> = node!(0, { no_equals }); // the same value must still reach the node
                let body_runs: SourceHandle<u32> = node!(0);
                let child_runs: SourceHandle<u32> = node!(0);
                let node: DerivedHandle<u32> = node!(
                    |tick| {
                        body_runs.update(|n: &u32| n + 1);
                        if let Some(handle) = &*me.get() {
                            lithia::reflow(handle);
                        }
                        *tick.get()
                    },
                    { equals: lithia::eq },
                );
                let child: DerivedHandle<()> = node!(|node| child_runs.update(|n: &u32| n + 1));
                (me, tick, body_runs, child_runs, node, child)
            });
            scope.flush();
            scope.batch(|| {
                me.set(Some(node.clone()));
                tick.set(0);
            });
            scope.flush();
            assert_eq!((*body_runs.get(), *child_runs.get()), (2, 2));
            me.set(None);
        });
    });
}

/// An effect lives while its parent can change: one on `count` keeps running, one on a dropped
/// source is freed with it, and a scoped one stops with its handle (Case J).
#[test]
fn case_j_an_effect_lives_while_its_parent_can_change() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (count, runs, local, scoped_runs, scoped): (
                SourceHandle<i32>,
                SourceHandle<u32>,
                SourceHandle<i32>,
                SourceHandle<u32>,
                DerivedHandle<()>,
            ) = scope.batch(|| {
                let count: SourceHandle<i32> = node!(0);
                let runs: SourceHandle<u32> = node!(0);
                let local: SourceHandle<i32> = node!(0);
                let scoped_runs: SourceHandle<u32> = node!(0);
                node!(|count| runs.update(|n: &u32| n + 1));
                node!(|local| runs.update(|n: &u32| n + 1));
                let scoped: DerivedHandle<()> = node!(|count| scoped_runs.update(|n: &u32| n + 1)).scoped();
                (count, runs, local, scoped_runs, scoped)
            });
            scope.flush();
            assert_eq!(scope.live(), 7);
            drop(local);
            drop(scoped); // a scoped effect stops when its last handle drops
            scope.flush();
            assert_eq!(scope.live(), 4);
            scope.batch(|| count.set(1));
            scope.flush();
            assert_eq!((*runs.get(), *scoped_runs.get()), (3, 1));
        });
    });
}

#[test]
fn case_e_failure_follows_a_failing_parent() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (n, inv, strict, lenient): (
                SourceHandle<i32>,
                DerivedHandle<i32>,
                DerivedHandle<i32>,
                DerivedHandle<i32>,
            ) = scope.batch(|| {
                let n: SourceHandle<i32> = node!(1);
                let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get());
                let strict: DerivedHandle<i32> = node!(|inv| *inv.get() + 1, { resilience: NONE });
                let lenient: DerivedHandle<i32> = node!(|inv| *inv.get() + 2);
                (n, inv, strict, lenient)
            });
            scope.flush();
            scope.batch(|| n.set(0));
            scope.flush();
            assert!(inv.node.state().get() == State::Failed);
            assert!(strict.node.state().get() == State::Failed);
            assert!(lenient.node.state().get() == State::Ready);
            scope.batch(|| n.set(4));
            scope.flush();
            assert_eq!((*inv.get(), *strict.get()), (25, 26));
            assert!(strict.node.state().get() == State::Ready);
        });
    });
}

/// A deferred write runs after the propagation window settles, in a fresh one, and the scope waits for it.
#[test]
fn case_x_defer_feeds_back_once() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, runs, _bump): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
                let x: SourceHandle<u32> = node!(0);
                let runs: SourceHandle<u32> = node!(0);
                let bump: DerivedHandle<()> = node!(|x| {
                    runs.update(|n: &u32| n + 1);
                    if *x.get() == 0 {
                        let later: SourceHandle<u32> = x.clone();
                        lithia::defer(move || later.set(1));
                    }
                });
                (x, runs, bump)
            });
            scope.flush();
            assert_eq!((*x.get(), *runs.get()), (1, 2));
            lithia::dispose(&x);
        });
    });
}

/// An async run released its children at its suspension; a write supersedes it while it is
/// suspended, and the children end on the restarted run's result (Case D, spec §7.3 item 4).
#[test]
fn case_d_a_write_supersedes_a_suspended_run() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (id, name, seen, _view): (
                SourceHandle<u32>,
                DerivedHandle<String>,
                SourceHandle<String>,
                DerivedHandle<()>,
            ) = scope.batch(|| {
                let id: SourceHandle<u32> = node!(7);
                let name: DerivedHandle<String> = node!(async |id| {
                    let value: u32 = *id.get();
                    SuspendOnce(false).await;
                    format!("user-{value}")
                });
                let seen: SourceHandle<String> = node!(String::new());
                let view: DerivedHandle<()> = node!(|name| seen.set((*name.get()).clone()));
                (id, name, seen, view)
            });
            model::run_one();
            scope.batch(|| id.set(8));
            scope.settle(&id); // flush never waits for async results; settled does
            assert_eq!(name.get().as_str(), "user-8");
            assert_eq!(seen.get().as_str(), "user-8");
            assert!(model::quiet(&id));
        });
    });
}

/// A write to an async source supersedes its block, before or after it starts (Case G).
#[test]
fn case_g_a_write_stops_an_async_source() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (slow, copy): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
                let slow: SourceHandle<u32> = node!(async {
                    SuspendOnce(false).await;
                    1
                });
                let copy: DerivedHandle<u32> = node!(|slow| *slow.get());
                (slow, copy)
            });
            model::run_one();
            scope.batch(|| slow.set(2));
            scope.settle(&slow);
            assert_eq!((*slow.get(), *copy.get()), (2, 2));
            assert!(slow.node.state().get() == State::Ready);
            assert!(model::quiet(&slow));
        });
    });
}
