// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Handles, disposal, leases, falls, rises and trials racing runs (spec §10).

use super::*;

/// A node is disposed of while its run may be in flight: its child ends on the last value it had, whichever that is.
#[test]
fn dispose_during_a_run_settles() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, d, tail): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
                let a: SourceHandle<i32> = node!(1);
                let d: DerivedHandle<i32> = node!(|a| *a.get() + 1);
                let tail: DerivedHandle<i32> = node!(|d| *d.get() * 10);
                (a, d, tail)
            });
            scope.flush();
            scope.batch(|| a.set(2));
            model::run_one();
            lithia::dispose(&d);
            scope.flush();
            assert!(d.node.state().get() == State::Ghost);
            assert_eq!(*tail.node.state().get(), State::Ready);
            assert!([20, 30].contains(&*tail.get()), "{}", *tail.get());
            assert!(model::quiet(&a) && model::quiet(&tail));
        });
    });
}

/// A write frames through a node another thread disposes of: the ghost's retire may release its child before the write's
/// walk reaches it, which then skips the ghost. The child runs on the node's last item, or finds it gone (spec §10.4).
#[test]
fn a_write_frames_through_a_node_being_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, m, c): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let x: SourceHandle<u32> = node!(1);
            let m: DerivedHandle<u32> = node!(|x| *x.get() + 1);
            // A run that has no part in `m`'s last item counts the ghost as 0.
            let c: DerivedHandle<u32> = node!(|x, m| *x.get() + m.try_get().map_or(0, |v: lithia::Ref<u32>| *v));
            (x, m, c)
        });
        scope.flush();
        let doomed: DerivedHandle<u32> = m.clone();
        let disposer: loom::thread::JoinHandle<()> = loom::thread::spawn(move || lithia::dispose(&doomed));
        scope.batch(|| x.set(2));
        disposer.join().unwrap();
        scope.flush();
        assert!(m.node.state().get() == State::Ghost);
        assert!([2, 4, 5].contains(&*c.get()), "{}", *c.get());
        assert!(model::quiet(&x) && model::quiet(&c));
    });
}

/// A last-handle drop on one thread races a top-level creation on the same node on another;
/// both nodes are freed whichever lands first (spec §10.1, §11.4 step 1).
#[test]
fn a_last_handle_drop_races_a_creation() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, seen): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| (node!(1), node!(0)));
        let (other, seen_there): (SourceHandle<u32>, SourceHandle<u32>) = (n.clone(), seen.clone());
        let creator: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let made: DerivedHandle<()> = there.batch(|| node!(|other| seen_there.set(*other.get())));
            drop(other);
            drop(made);
            there
        });
        drop(n);
        let there: ModelScope = creator.join().unwrap();
        scope.flush();
        there.flush();
        assert_eq!((scope.live(), there.live()), (1, 0));
    });
}

/// A node created while its only parent is disposed runs once: on the parent's value, made before the disposal, or made
/// after it, it fails as it reads the ghost.
#[test]
fn a_creation_races_the_disposal_of_its_only_parent() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let p: SourceHandle<u32> = scope.batch(|| node!(1));
        let parent: SourceHandle<u32> = p.clone();
        let creator: loom::thread::JoinHandle<(ModelScope, DerivedHandle<u32>)> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let orphan: DerivedHandle<u32> = there.batch(|| node!(|parent| *parent.get()));
            (there, orphan)
        });
        lithia::dispose(&p);
        let (there, orphan): (ModelScope, DerivedHandle<u32>) = creator.join().unwrap();
        scope.flush();
        there.flush();
        match *orphan.node.state().get() {
            State::Ready => assert_eq!(*orphan.get(), 1),
            shown => assert_eq!(shown, State::Failed),
        }
        assert!(model::quiet(&orphan));
    });
}

/// A node made while its parent is there, as the disposal of that notes the children it had, runs on the last value too.
#[test]
fn a_second_child_made_before_the_disposal_ends_runs_on_the_last_value() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let p: SourceHandle<u32> = scope.batch(|| node!(1));
        let parent: SourceHandle<u32> = p.clone();
        let first: DerivedHandle<u32> = scope.batch(|| node!(|parent| *parent.get()));
        scope.flush();
        let parent: SourceHandle<u32> = p.clone();
        let creator: loom::thread::JoinHandle<(ModelScope, DerivedHandle<u32>, bool)> =
            loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                let (second, made_before): (DerivedHandle<u32>, bool) = there.batch(|| {
                    let of_second: SourceHandle<u32> = parent.clone();
                    let second: DerivedHandle<u32> = node!(|of_second| *of_second.get());
                    (second, *parent.node.state().get() == State::Ready)
                });
                (there, second, made_before)
            });
        lithia::dispose(&p);
        let (there, second, made_before): (ModelScope, DerivedHandle<u32>, bool) = creator.join().unwrap();
        scope.flush();
        there.flush();
        if made_before {
            assert_eq!((*second.node.state().get(), *second.get()), (State::Ready, 1));
        }
        assert_eq!((*first.node.state().get(), *first.get()), (State::Ready, 1));
    });
}

/// A non-resilient node created, and run on the worker, while one of its parents is disposed ends
/// failed: the disposal fails it, or its first run already sees the ghost.
#[test]
fn a_creation_races_the_disposal_of_one_parent() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (p, k): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| (node!(1), node!(2)));
            let (parent, live): (SourceHandle<u32>, SourceHandle<u32>) = (p.clone(), k.clone());
            let creator: loom::thread::JoinHandle<(ModelScope, DerivedHandle<u32>)> = loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                let strict: DerivedHandle<u32> =
                    there.batch(|| node!(|parent, live| *live.get(), { resilience: NONE }));
                (there, strict)
            });
            lithia::dispose(&p);
            let (there, strict): (ModelScope, DerivedHandle<u32>) = creator.join().unwrap();
            scope.flush();
            there.flush();
            assert_eq!(strict.node.state().get(), State::Failed);
            drop(k);
        });
    });
}

/// A handle a `move` block moves out drops while the block's lease ends on the worker: it is
/// counted once either way, so the watcher of its node goes with it.
#[test]
fn a_moved_out_handle_drops_while_its_lease_ends() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let slot: std::sync::Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = Default::default();
            let out: std::sync::Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = slot.clone();
            let block: SourceHandle<()> = scope.batch(|| {
                let t: SourceHandle<u32> = node!(1);
                node!(|t| {
                    let _ = t.get();
                });
                node!(async move {
                    *out.lock().unwrap() = Some(t);
                })
            });
            let moved: SourceHandle<u32> = loop {
                if let Some(handle) = slot.lock().unwrap().take() {
                    break handle;
                }
                loom::thread::yield_now();
            };
            drop(moved);
            scope.flush();
            drop(block);
            scope.flush();
            assert_eq!(scope.live(), 0);
        });
    });
}

/// A moved-out handle drops on the main thread while its block's lease ends on the worker, after
/// support let go of `e`: nothing stays held either way (found by TLC, `docs/tla`).
#[test]
fn a_moved_out_handle_drops_while_its_lease_ends_and_support_has_let_go() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let slot: Arc<(loom::sync::Mutex<Option<SourceHandle<u32>>>, loom::sync::Condvar)> =
                Arc::new((loom::sync::Mutex::new(None), loom::sync::Condvar::new()));
            let out: Arc<(loom::sync::Mutex<Option<SourceHandle<u32>>>, loom::sync::Condvar)> = slot.clone();
            let (y, z): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
                let t: SourceHandle<u32> = node!(1);
                let y: SourceHandle<u32> = node!(1);
                let z: SourceHandle<u32> = node!(1);
                let e: DerivedHandle<u32> = node!(|t| *t.get());
                node!(|e, y| {
                    let _ = (e.get(), y.get());
                });
                let block: SourceHandle<()> = node!(async move {
                    *out.0.lock().unwrap() = Some(t);
                    out.1.notify_one();
                });
                // Keeps the block alive without anchoring it, so support lets go of `e`.
                node!(|z| {
                    let _ = (z.get(), block.get());
                });
                (y, z)
            });
            let moved: SourceHandle<u32> = {
                let mut guard: loom::sync::MutexGuard<'_, Option<SourceHandle<u32>>> = slot.0.lock().unwrap();
                loop {
                    if let Some(handle) = guard.take() {
                        break handle;
                    }
                    guard = slot.1.wait(guard).unwrap();
                }
            };
            drop(moved);
            scope.flush();
            drop(y); // `e` and its child go; `z`, the block and its keeper stay
            scope.flush();
            assert_eq!(scope.live(), 3);
            drop(z);
            scope.flush();
            assert_eq!(scope.live(), 0);
        });
    });
}

/// A parent's and its child's last handles drop at once: both are examined, and both freed.
#[test]
fn a_parent_and_its_child_drop_their_last_handles_at_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (p, c): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let p: SourceHandle<u32> = node!(1);
            let c: DerivedHandle<u32> = node!(|p| *p.get());
            (p, c)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(c));
        drop(p);
        other.join().unwrap();
        assert_eq!(scope.live(), 0);
    });
}

/// A body anchors `m` for a moment on the worker while a fall from upstream settles `m`:
/// `m`'s watcher is let go of and freed either way.
#[test]
fn anchors_cross_zero_during_a_fall_from_upstream() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (s, trigger): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
                let s: SourceHandle<u32> = node!(1);
                let trigger: SourceHandle<u32> = node!(0);
                let m: DerivedHandle<u32> = node!(|s| *s.get());
                node!(|m| {
                    let _ = m.get();
                });
                node!(|trigger| {
                    let _ = trigger.get();
                    let _ = m.accessor(); // a temporary anchor on `m`
                });
                (s, trigger)
            });
            scope.flush();
            assert_eq!(scope.live(), 5);
            scope.batch(|| trigger.set(1));
            drop(s);
            scope.flush();
            assert_eq!(scope.live(), 4); // the trigger's effect still holds `m`, and `m` holds `s`
        });
    });
}

/// `m`'s last handle drops while a body on the worker anchors `m` again, so its count may fall to zero and then rise;
/// `w`, which only `m`'s anchor supports, ends held by support, never let go or held again by the rise (spec §10.1).
#[test]
fn a_rise_from_zero_races_a_fall() {
    // A body's read-only capture keeps `w` alive meanwhile.
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let slot: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let kept: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = slot.clone();
            let (m, go, keeper_input): (DerivedHandle<u32>, SourceHandle<bool>, SourceHandle<u32>) =
                scope.batch(|| {
                    let s: SourceHandle<u32> = node!(1);
                    let m: DerivedHandle<u32> = node!(|s| *s.get());
                    let w: DerivedHandle<()> = node!(|m| {
                        let _ = m.get();
                    });
                    let keeper_input: SourceHandle<u32> = node!(0);
                    node!(|keeper_input| {
                        let _ = (keeper_input.get(), w.get());
                    });
                    let go: SourceHandle<bool> = node!(false);
                    node!(|go| {
                        if *go.get() {
                            *kept.lock().unwrap() = Some(m.accessor());
                        }
                    });
                    (m, go, keeper_input)
                });
            scope.flush();
            scope.batch(|| go.set(true));
            drop(m);
            scope.flush();
            drop(keeper_input); // only support can keep `w` now
            scope.flush();
            // s, m, w, the riser and its input; the keeper and its input are gone.
            assert_eq!(scope.live(), 5);
            drop(slot.lock().unwrap().take());
            drop(go);
            scope.flush();
            assert_eq!(scope.live(), 0);
        });
    });
}

/// A child's last handle drops while its parent's does: the child's fall settles nothing only if it finds
/// its flags in line, and then the parent's crossing down settles the child. Either way all are freed.
#[test]
fn a_parent_s_fall_races_a_child_s_fall() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (p, c): (DerivedHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let s: SourceHandle<u32> = node!(1);
            let p: DerivedHandle<u32> = node!(|s| *s.get());
            let c: DerivedHandle<u32> = node!(|p| *p.get());
            node!(|c| {
                let _ = c.get();
            });
            (p, c)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(c));
        drop(p);
        other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// Two falls on two threads cross down into one node, and each settles it; all are freed.
#[test]
fn two_falls_settle_one_node() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (s, u): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
            let s: SourceHandle<u32> = node!(1);
            let u: SourceHandle<u32> = node!(2);
            let m: DerivedHandle<u32> = node!(|s| *s.get());
            node!(|m, u| {
                let _ = (m.get(), u.get());
            });
            (s, u)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(u));
        drop(s);
        other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// `t`'s last handle drops inside an `update` closure, with `x`'s write lock held: its fall lets go of
/// `t`'s watcher, and what that frees drops only once the closure has returned (spec §10.3).
#[test]
fn a_let_go_inside_an_update_closure() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (x, held): (SourceHandle<u32>, std::sync::Mutex<Option<SourceHandle<u32>>>) = scope.batch(|| {
                let x: SourceHandle<u32> = node!(0);
                let t: SourceHandle<u32> = node!(1);
                node!(|x| {
                    let _ = x.get();
                });
                node!(|t| {
                    let _ = t.get();
                });
                (x, std::sync::Mutex::new(Some(t)))
            });
            scope.flush();
            scope.batch(|| {
                x.update(|v: &u32| {
                    drop(held.lock().unwrap().take());
                    v + 1
                })
            });
            scope.flush();
            assert_eq!(scope.live(), 2);
        });
    });
}

/// A fall from `k` settles a non-resilient child while the worker decides whether its parents fail
/// it, under the child's scheduling lock and then its parent list's, which settling never takes.
#[test]
fn a_fall_alongside_a_resilience_decision() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (n, k): (SourceHandle<i32>, SourceHandle<i32>) = scope.batch(|| {
                let n: SourceHandle<i32> = node!(1);
                let k: SourceHandle<i32> = node!(1);
                let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get());
                node!(|inv, k| *inv.get() + *k.get(), { resilience: NONE });
                drop(inv);
                (n, k)
            });
            scope.flush();
            scope.batch(|| n.set(0));
            drop(k); // a fall from `k` that settles the non-resilient child
            scope.flush();
            assert_eq!(scope.live(), 4); // the child still hangs off `n` through `inv`
        });
    });
}

/// A `move` body takes the only handle to `b` while another thread's fall from `k` settles `b`'s
/// watcher: the handle's count drops only once the body's writer edge exists (Case AS).
#[test]
fn case_as_a_move_body_takes_the_only_handle() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b, k, seen): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) = scope
            .batch(|| {
                let a: SourceHandle<u32> = node!(1);
                let b: SourceHandle<u32> = node!(0);
                let k: SourceHandle<u32> = node!(0);
                let seen: SourceHandle<u32> = node!(0);
                node!(|b, k| {
                    let _ = k.get();
                    seen.set(*b.get());
                });
                (a, b, k, seen)
            });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(k));
        let from_a: SourceHandle<u32> = a.clone();
        scope.batch(move || {
            node!(move |from_a| b.set(*from_a.get() * 2));
        });
        other.join().unwrap();
        scope.flush();
        assert_eq!((scope.live(), *seen.get()), (6, 2));
        scope.batch(|| a.set(3));
        scope.flush();
        assert_eq!(*seen.get(), 6);
    });
}

/// A scoped node's last handle drops while a fall from upstream settles it: the node and the
/// effect hanging off it are freed, though the effect has a second, long-lived parent (Case AT).
#[test]
fn case_at_a_scoped_nodes_last_handle_races_a_fall_from_upstream() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (rates, input, price): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let rates: SourceHandle<u32> = node!(2);
            let input: SourceHandle<u32> = node!(3);
            let price: DerivedHandle<u32> = node!(|input, rates| *input.get() * *rates.get()).scoped();
            node!(|price, rates| {
                let _ = (price.get(), rates.get());
            });
            (rates, input, price)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(price));
        drop(input);
        other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 1);
        drop(rates);
    });
}

/// A node support let go of starts no further run, though the task ending its last one still holds it as a write
/// arrives (spec §7.2, Creator order; §10.2).
#[test]
fn a_write_meets_the_ending_run_of_a_node_support_let_go_of() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let (rates, price, record): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let rates: SourceHandle<u32> = node!(1);
            let price: SourceHandle<u32> = node!(2).scoped();
            let counted: Arc<AtomicUsize> = runs.clone();
            let record: DerivedHandle<()> = node!(|price, rates| {
                let _ = (price.get(), rates.get());
                counted.fetch_add(1, Ordering::SeqCst);
            });
            (rates, price, record)
        });
        scope.flush();
        let task: model::TaskReference = model::task_reference(&record);
        drop(record);
        let ending: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(task));
        drop(price); // only the ending task holds the effect now
        scope.batch(|| rates.set(2));
        scope.flush();
        ending.join().unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1, "it ran on a write made after support let go of it");
        assert_eq!(scope.live(), 1);
        drop(rates);
    });
}

/// Keeps a reader of an effect nothing else reaches, on a thread of its own, as a write reaches the effect, which has
/// declined a run already if `owing`; a clone keeps it, or a child that captures it. What the effect's runs read.
fn an_anchor_returns_beside_a_write(owing: bool, by_capture: bool) -> Vec<u32> {
    let scope: ModelScope = ModelScope::new();
    let seen: Arc<loom::sync::Mutex<Vec<u32>>> = Arc::new(loom::sync::Mutex::new(Vec::new()));
    let (rates, price, record): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
        let rates: SourceHandle<u32> = node!(1);
        let price: SourceHandle<u32> = node!(2).scoped();
        let sees: Arc<loom::sync::Mutex<Vec<u32>>> = seen.clone();
        let record: DerivedHandle<()> = node!(|price, rates| {
            let _ = price.get();
            sees.lock().unwrap().push(*rates.get());
        });
        (rates, price, record)
    });
    scope.flush();
    let state: lithia::StateReader = record.node.state();
    drop((record, price)); // only the reader holds the effect now, and it is not kept yet
    if owing {
        scope.batch(|| rates.set(2));
        scope.flush();
        assert_eq!(*seen.lock().unwrap(), [1], "nothing reaches it");
    }
    let there: ModelScope = scope.clone();
    let keeping: loom::thread::JoinHandle<(Option<DerivedHandle<()>>, lithia::StateReader)> =
        loom::thread::spawn(move || {
            there.batch(|| {
                if by_capture {
                    let child: DerivedHandle<()> = node!(|state| {
                        let _ = state.get();
                    });
                    (Some(child), state)
                } else {
                    (None, state.clone())
                }
            })
        });
    scope.batch(|| rates.set(3));
    scope.flush();
    let kept: (Option<DerivedHandle<()>>, lithia::StateReader) = keeping.join().unwrap();
    scope.flush();
    drop((kept, rates));
    scope.flush();
    assert_eq!(scope.live(), 0);
    std::mem::take(&mut *seen.lock().unwrap())
}

/// An anchor returns to a node as a run of it is declined: the run starts for the write or for the anchor, whichever
/// comes second, and once (spec §7.2, Creator order).
#[test]
fn an_anchor_returns_as_a_node_declines_a_run() {
    check(|| assert_eq!(an_anchor_returns_beside_a_write(false, false), [1, 3]));
}

/// A child captures a reader of a node nothing else reaches as a run of it is declined: the run starts once, for the
/// write or for the capture (spec §3.4, §7.2, Creator order).
#[test]
fn a_capture_reaches_a_node_as_it_declines_a_run() {
    check(|| assert_eq!(an_anchor_returns_beside_a_write(false, true), [1, 3]));
}

/// An anchor returns to a node that owes a run as a write starts one: the owed run comes first, or that run serves it
/// (spec §7.2, Creator order).
#[test]
fn an_anchor_returns_to_a_node_that_owes_a_run_beside_a_write() {
    check(|| {
        let seen: Vec<u32> = an_anchor_returns_beside_a_write(true, false);
        assert!([&[1, 3][..], &[1, 2, 3]].contains(&seen.as_slice()), "{seen:?}");
    });
}

/// A loop `s → d → w ⇒ s` loses its last anchor on the main thread, whose trial races a body on the worker anchoring
/// `d` again: the trial sees the rise, or lets go and the rise holds again what it reaches, `w` included (spec §10.1).
#[test]
fn a_trial_races_an_anchor_s_return() {
    // A capture keeps `w` in memory meanwhile, and `w` ends held by support.
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let slot: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let kept: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = slot.clone();
            let (s, go, keeper_input): (SourceHandle<u32>, SourceHandle<bool>, SourceHandle<u32>) = scope.batch(|| {
                let s: SourceHandle<u32> = node!(1, { equals: lithia::eq });
                let d: DerivedHandle<u32> = node!(|s| *s.get());
                let w: DerivedHandle<()> = node!(|d| {
                    if *d.get() > 5 {
                        s.set(5);
                    }
                });
                let keeper_input: SourceHandle<u32> = node!(0);
                node!(|keeper_input| {
                    let _ = (keeper_input.get(), w.get());
                });
                let go: SourceHandle<bool> = node!(false);
                node!(|go| {
                    if *go.get() {
                        *kept.lock().unwrap() = Some(d.accessor());
                    }
                });
                (s, go, keeper_input)
            });
            scope.flush();
            scope.batch(|| go.set(true));
            drop(s); // the loop's last anchor: a trial from `s`
            scope.flush();
            drop(keeper_input); // only support can keep `w` now
            scope.flush();
            // s, d, w, the riser and its input; the keeper and its input are gone.
            assert_eq!(scope.live(), 5);
            drop(slot.lock().unwrap().take());
            drop(go);
            scope.flush();
            assert_eq!(scope.live(), 0);
        });
    });
}

/// The same loop loses its last anchor while a body on the worker creates a child of `d`: the
/// child counts `d` as it is, and its creator keeps it whatever the trial decides (spec §10.1).
#[test]
fn a_trial_races_a_new_child() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (s, go): (SourceHandle<u32>, SourceHandle<bool>) = scope.batch(|| {
                let s: SourceHandle<u32> = node!(1, { equals: lithia::eq });
                let d: DerivedHandle<u32> = node!(|s| *s.get());
                node!(|d| {
                    if *d.get() > 5 {
                        s.set(5);
                    }
                });
                let go: SourceHandle<bool> = node!(false);
                node!(|go| {
                    if *go.get() {
                        node!(|d| *d.get());
                    }
                });
                (s, go)
            });
            scope.flush();
            scope.batch(|| go.set(true));
            drop(s);
            scope.flush();
            // The writer is let go of; the child, held by its creator's run, holds `d`, which holds `s`.
            assert_eq!(scope.live(), 5);
            drop(go);
            scope.flush();
            assert_eq!(scope.live(), 0);
        });
    });
}

/// A two-way binding loses both anchors at once on two threads: two trials meet in one loop, the
/// younger hands its candidates to the older, and the loop is let go of once (spec §10.1, Case AS).
#[test]
fn two_trials_meet_in_one_loop() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
            let a: SourceHandle<u32> = node!(0, { equals: lithia::eq });
            let b: SourceHandle<u32> = node!(0, { equals: lithia::eq });
            let (from_a, to_b): (SourceHandle<u32>, SourceHandle<u32>) = (a.clone(), b.clone());
            node!(move |from_a| to_b.set(*from_a.get()));
            let (from_b, to_a): (SourceHandle<u32>, SourceHandle<u32>) = (b.clone(), a.clone());
            node!(move |from_b| to_a.set(*from_b.get()));
            (a, b)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(b));
        drop(a);
        other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// Drops what it holds inside the operation that frees it, then holds that operation open until
/// `released` is set, so the crossings the drop caused wait.
struct Gate<T> {
    held: Option<T>,
    dropped: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}

impl<T> Drop for Gate<T> {
    fn drop(&mut self) {
        drop(self.held.take());
        self.dropped.store(true, Ordering::SeqCst);
        wait_for(&self.released);
    }
}

/// The absorbed rise (the lifetimes model's `MCReturnCounted`): the main thread's crossing raises `a` for the worker's
/// rise, which walks down first and returns only once `e`, below it, is in line (spec §10.1).
#[test]
fn an_absorbed_rise_finishes_the_cascade_below_it() {
    // Returning earlier, the rise would let `y`'s fall free `c`, an effect on `e` and `y` that `a`'s anchor still
    // reaches. The main thread drops `a`'s last handle in an operation the gate holds open, so its crossing waits,
    // while the worker anchors `a`, lets go, anchors it again and drops `y`. A second gate, freed between
    // the main thread's crossings of `a` and `e`, waits for `y`'s fall: whether `c` is freed turns on
    // reference counts loom does not see, so it would not reach that order by itself.
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let flag = || -> Arc<AtomicBool> { Arc::new(AtomicBool::new(false)) };
            let (dropped, released, y_fell): (Arc<AtomicBool>, Arc<AtomicBool>, Arc<AtomicBool>) =
                (flag(), flag(), flag());
            let (dropped_seen, released_set, y_fell_set): (Arc<AtomicBool>, Arc<AtomicBool>, Arc<AtomicBool>) =
                (dropped.clone(), released.clone(), y_fell.clone());
            let slot: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let y_slot: Arc<loom::sync::Mutex<Option<SourceHandle<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let (kept, y_kept): (
                Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>>,
                Arc<loom::sync::Mutex<Option<SourceHandle<u32>>>>,
            ) = (slot.clone(), y_slot.clone());
            let (go, trigger): (SourceHandle<bool>, SourceHandle<u32>) = scope.batch(|| {
                let s: SourceHandle<u32> = node!(1);
                let a: DerivedHandle<u32> = node!(|s| *s.get());
                let e: DerivedHandle<u32> = node!(|a| *a.get());
                let y: SourceHandle<u32> = node!(0);
                node!(|e, y| {
                    let _ = (e.get(), y.get());
                });
                *y_kept.lock().unwrap() = Some(y);
                let go: SourceHandle<bool> = node!(false);
                node!(|go| {
                    if *go.get() {
                        wait_for(dropped_seen);
                        drop(a.accessor()); // a rise from zero, then a fall that lets go of `a` and `e`
                        released_set.store(true, Ordering::SeqCst);
                        *kept.lock().unwrap() = Some(a.accessor()); // a rise the main thread's crossing may absorb
                        drop(y_kept.lock().unwrap().take()); // y falls
                        y_fell_set.store(true, Ordering::SeqCst);
                    }
                });
                // Settled with `a` and let go, so freed before the crossings `a`'s reaches.
                let between: Gate<()> = Gate { held: None, dropped: flag(), released: y_fell };
                let from_s: SourceHandle<u32> = s.clone();
                let z: DerivedHandle<u32> = node!(move |from_s| {
                    let _ = &between;
                    *from_s.get()
                });
                let trigger: SourceHandle<u32> = node!(0);
                let gate: Gate<(DerivedHandle<u32>, DerivedHandle<u32>)> =
                    Gate { held: Some((a, z)), dropped, released };
                let watched: SourceHandle<u32> = trigger.clone();
                node!(move |watched| {
                    let _ = (watched.get(), &gate);
                });
                (go, trigger)
            });
            scope.flush();
            scope.batch(|| go.set(true));
            // The gate's effect is freed in the operation `trigger`'s fall runs, and drops `a` there.
            drop(trigger);
            scope.flush();
            // An anchor on `a` reaches `c`: s, a, e, c, y, go and its effect, whatever the order.
            assert_eq!(scope.live(), 7);
            drop(slot.lock().unwrap().take());
            drop(go);
            scope.flush();
            assert_eq!(scope.live(), 0);
        });
    });
}

/// A rise onto a node whose child another thread's rise has raised already finishes the cascade below that child before it
/// returns: a handle dropped next frees no node the cascade has yet to count (spec §10.1).
#[test]
fn a_rise_onto_a_cascade_of_another_thread_finishes_it() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (of_a, of_b, y): (lithia::StateReader, lithia::StateReader, SourceHandle<u32>) = scope.batch(|| {
            let s: SourceHandle<u32> = node!(1);
            let a: DerivedHandle<u32> = node!(|s| *s.get());
            let b: DerivedHandle<u32> = node!(|a| *a.get());
            let c: DerivedHandle<u32> = node!(|b| *b.get());
            let y: SourceHandle<u32> = node!(0);
            node!(|c, y| {
                let _ = (c.get(), y.get());
            });
            (a.node.state(), b.node.state(), y)
        });
        scope.flush();
        // Only `y` keeps the effect on `c`; a clone of a reader is a handle of its node.
        let other: loom::thread::JoinHandle<[lithia::StateReader; 2]> = loom::thread::spawn(move || {
            let raised: [lithia::StateReader; 2] = [of_a.clone(), of_a];
            drop(y); // from now on `a` keeps the effect
            raised
        });
        let kept: lithia::StateReader = of_b.clone();
        let raised: [lithia::StateReader; 2] = other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 6, "the handles of `a` and `b` reach the effect on `c`");
        drop((kept, of_b, raised));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A loop `s ⇄ d` with `c` reading `s` and `e` reading `c`: the state reader of `d`, and the handles on `s`, `c` and `e`.
type LoopAndReaders = (lithia::StateReader, SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>);

/// Makes the loop, held by `s`, `c` and `e`; `d` writes `s`, so what holds `d` holds all four.
fn loop_with_two_readers_below() -> LoopAndReaders {
    let s: SourceHandle<u32> = node!(1, { equals: lithia::eq });
    let back: SourceHandle<u32> = s.clone();
    let d: DerivedHandle<u32> = node!(|s| {
        if *s.get() > 5 {
            back.set(5);
        }
        *s.get()
    });
    let c: DerivedHandle<u32> = node!(|s| *s.get());
    let e: DerivedHandle<u32> = node!(|c| *c.get());
    (d.node.state(), s, c, e)
}

/// A trial lets go of `s` before a new handle on `d` flags it, and raises `s` again: `c`, which fell meanwhile, is
/// raised by that rise or by the trial's thread, whichever comes later, and holds `e` (spec §10.1).
#[test]
fn a_rise_that_flagged_a_trial_finishes_what_the_trial_raised_again() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (of_d, s, c, e): LoopAndReaders = scope.batch(loop_with_two_readers_below);
        scope.flush();
        let other: loom::thread::JoinHandle<[lithia::StateReader; 2]> = loom::thread::spawn(move || {
            drop(c); // only `s` holds `c` from now on
            let raised: [lithia::StateReader; 2] = [of_d.clone(), of_d];
            drop(e); // and only `d`, by way of `s` and `c`, holds `e`
            raised
        });
        drop(s); // the loop's last anchor: a trial from `s`, which lets go of it before `d`
        let raised: [lithia::StateReader; 2] = other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 4, "the handle on `d` reaches `s`, `c` and `e`");
        drop(raised);
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// Two handles of a node, taken beside another thread's work unless that was over.
type Raising = loom::thread::JoinHandle<Option<[lithia::StateReader; 2]>>;

/// Whether the main thread's work is yet to end: what would come after it all has nothing to meet, and is left out, so
/// that three threads stay few enough interleavings.
struct InTime(loom::sync::Arc<loom::sync::atomic::AtomicBool>);

impl InTime {
    fn new() -> InTime {
        InTime(loom::sync::Arc::new(loom::sync::atomic::AtomicBool::new(true)))
    }

    /// Takes a handle through `reader` on a thread of its own, then does `next`, unless the work is over.
    fn raise(&self, reader: lithia::StateReader, next: impl FnOnce() + 'static) -> Raising {
        let in_time: loom::sync::Arc<loom::sync::atomic::AtomicBool> = self.0.clone();
        loom::thread::spawn(move || {
            in_time.load(loom::sync::atomic::Ordering::SeqCst).then(|| {
                let raised: [lithia::StateReader; 2] = [reader.clone(), reader];
                next();
                raised
            })
        })
    }

    fn is_over(&self) {
        self.0.store(false, loom::sync::atomic::Ordering::SeqCst);
    }
}

/// The last handle on `c` goes as one on `a` comes, whose rise counts on `c` before `c`'s fall is made. A handle on `b`,
/// between them, finds no mark to follow: the fall must take nothing from `d`, or `e` below it is lost (spec §10.1).
#[test]
fn a_rise_beside_a_fall_that_has_begun_keeps_what_is_below_it() {
    check_with_preemptions(2, || {
        let scope: ModelScope = ModelScope::new();
        let (of_a, of_b, c, d): (lithia::StateReader, lithia::StateReader, DerivedHandle<u32>, DerivedHandle<u32>) =
            scope.batch(|| {
                let s: SourceHandle<u32> = node!(1);
                let a: DerivedHandle<u32> = node!(|s| *s.get());
                let b: DerivedHandle<u32> = node!(|a| *a.get());
                let c: DerivedHandle<u32> = node!(|b| *b.get());
                let d: DerivedHandle<u32> = node!(|c| *c.get());
                node!(|d| _ = *d.get());
                (a.node.state(), b.node.state(), c, d)
            });
        scope.flush();
        let fall: InTime = InTime::new();
        let above: Raising = fall.raise(of_a, || {});
        // From then on only `b`, by way of `c`, holds `d`.
        let between: Raising = fall.raise(of_b, move || drop(d));
        drop(c);
        fall.is_over();
        let raised: [Option<[lithia::StateReader; 2]>; 2] = [above.join().unwrap(), between.join().unwrap()];
        scope.flush();
        if raised.iter().all(Option::is_some) {
            assert_eq!(scope.live(), 6, "the handle on `b` reaches `c`, `d` and `e`");
        }
        drop(raised);
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A scoped output `x` and, below it, `r`, held by nothing else, `q`, by its handle too, and a node on `q`: what keeps
/// the host-node, then `x`, the state of `r`, which holds nothing, and `q`.
type ReadersOfAnOutput =
    ((SourceHandle<u32>, DerivedHandle<u32>), DerivedHandle<u32>, lithia::StateReader, DerivedHandle<u32>);

fn readers_of_a_scoped_output(scope: &ModelScope) -> ReadersOfAnOutput {
    let (n, x, y): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
        let n: SourceHandle<u32> = node!(1);
        let host = node!(|n| (x: u32, y: u32) { emit { x: *n.get(), y: 0 } });
        (n, host.x.clone(), host.y.clone())
    });
    x.node.scope();
    let (r, q): (DerivedHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
        let r: DerivedHandle<u32> = node!(|x| *x.get());
        let q: DerivedHandle<u32> = node!(|r| *r.get());
        node!(|q| _ = *q.get());
        (r, q)
    });
    scope.flush();
    ((n, y), x, r.node.state(), q)
}

/// Two threads each take a handle on a scoped output that nothing held, so whose readers had stopped: they go on before
/// either has its handle, and what only that handle holds from then on is not lost (spec §10.1, §10.2).
#[test]
fn two_first_handles_of_a_scoped_output_both_wait_for_its_readers() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (host, x, of_r, q): ReadersOfAnOutput = readers_of_a_scoped_output(&scope);
        let (of_x, of_x_there): (lithia::StateReader, lithia::StateReader) = (x.node.state(), x.node.state());
        drop(x);
        scope.flush();
        let nodes: usize = scope.live();
        let other: loom::thread::JoinHandle<[lithia::StateReader; 2]> =
            loom::thread::spawn(move || [of_x_there.clone(), of_x_there]);
        let raised: [lithia::StateReader; 2] = [of_x.clone(), of_x];
        drop(q); // from now on only `x`, by way of `r`, holds `q` and the node on it
        let raised_there: [lithia::StateReader; 2] = other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), nodes, "the handles on `x` reach `r`, `q` and the node on it");
        drop((raised, raised_there, of_r, host));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// The last handle on a scoped output goes on one thread as it comes, goes and comes again on another: the drop, late,
/// may find the last of those and let the readers go on itself, and that handle waits for them too (spec §10.1, §10.2).
#[test]
fn a_handle_of_a_scoped_output_waits_for_the_readers_a_late_drop_lets_go_on() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (host, x, of_r, q): ReadersOfAnOutput = readers_of_a_scoped_output(&scope);
        let (first, second): (lithia::StateReader, lithia::StateReader) = (x.node.state(), x.node.state());
        let nodes: usize = scope.live();
        let other: loom::thread::JoinHandle<[lithia::StateReader; 2]> = loom::thread::spawn(move || {
            drop([first.clone(), first]);
            let raised: [lithia::StateReader; 2] = [second.clone(), second];
            drop(q); // from now on only `x`, by way of `r`, holds `q` and the node on it
            raised
        });
        drop(x);
        let raised: [lithia::StateReader; 2] = other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), nodes, "the handle on `x` reaches `r`, `q` and the node on it");
        drop((raised, of_r, host));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// Two loops lose their anchors on two threads, `x ⇄ z` writing into `a ⇄ b`: a trial from `a` keeps its loop, which
/// `x`'s side writes, and a younger trial from `x` meeting it hands its candidates over (spec §10.1).
#[test]
fn a_younger_trial_hands_over_a_loop_beyond_the_older_one() {
    // Nothing writes back from `a ⇄ b` into `x ⇄ z`; the older trial tries the candidates handed over once it is done.
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b, x, z): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
            scope.batch(|| {
                let a: SourceHandle<u32> = node!(0, { equals: lithia::eq });
                let b: SourceHandle<u32> = node!(0, { equals: lithia::eq });
                let x: SourceHandle<u32> = node!(0, { equals: lithia::eq });
                let z: SourceHandle<u32> = node!(0, { equals: lithia::eq });
                let (from_a, to_b): (SourceHandle<u32>, SourceHandle<u32>) = (a.clone(), b.clone());
                node!(move |from_a| to_b.set(*from_a.get()));
                let (from_b, to_a): (SourceHandle<u32>, SourceHandle<u32>) = (b.clone(), a.clone());
                node!(move |from_b| to_a.set(*from_b.get()));
                let (from_x, to_z, also_a): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
                    (x.clone(), z.clone(), a.clone());
                node!(move |from_x| {
                    to_z.set(*from_x.get());
                    also_a.set(*from_x.get());
                });
                let (from_z, to_x): (SourceHandle<u32>, SourceHandle<u32>) = (z.clone(), x.clone());
                node!(move |from_z| to_x.set(*from_z.get()));
                (a, b, x, z)
            });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop((x, z)));
        drop((a, b));
        other.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}
