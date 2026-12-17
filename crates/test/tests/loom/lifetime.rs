// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Handles, disposal, leases, falls, rises and trials racing runs (spec §10).

use super::*;

/// Disposing a node while its run may be in flight settles the scope and leaves a ghost.
#[test]
fn dispose_during_a_run_settles() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, d, tail): (SourceNode<i32>, DerivedNode<i32>, DerivedNode<i32>) = scope.batch(|| {
                let a: SourceNode<i32> = node!(1);
                let d: DerivedNode<i32> = node!(|a| *a.get() + 1);
                let tail: DerivedNode<i32> = node!(|d| *d.get() * 10);
                (a, d, tail)
            });
            scope.batch(|| a.set(2));
            model::run_one();
            lithia::dispose(&d);
            scope.flush();
            assert!(matches!(lithia::status(&d), Status::Ghost));
            assert!(matches!(lithia::status(&tail), Status::Ghost));
            assert!(model::quiet(&a));
        });
    });
}

/// A write frames through a node another thread disposes of: the ghost's retire may release its
/// surviving child before the write's walk reaches the child, which then skips the ghost (spec §10.4).
#[test]
fn a_write_frames_through_a_node_being_disposed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, m, c): (SourceNode<u32>, DerivedNode<u32>, DerivedNode<u32>) = scope.batch(|| {
            let x: SourceNode<u32> = node!(1);
            let m: DerivedNode<u32> = node!(|x| *x.get() + 1);
            // Reading the ghost fails, so the survivor's rerun counts it as 0.
            let c: DerivedNode<u32> = node!(|x, m| *x.get() + m.try_get().map_or(0, |v: lithia::Ref<u32>| *v));
            (x, m, c)
        });
        scope.flush();
        let doomed: DerivedNode<u32> = m.clone();
        let disposer: loom::thread::JoinHandle<()> = loom::thread::spawn(move || lithia::dispose(&doomed));
        scope.batch(|| x.set(2));
        disposer.join().unwrap();
        scope.flush();
        assert!(matches!(lithia::status(&m), Status::Ghost));
        assert_eq!(*c.get(), 2);
        assert!(model::quiet(&x));
    });
}

/// A last-handle drop on one thread races a top-level creation on the same node on another;
/// both nodes are freed whichever lands first (spec §10.1, §11.4 step 1).
#[test]
fn a_last_handle_drop_races_a_creation() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, seen): (SourceNode<u32>, SourceNode<u32>) = scope.batch(|| (node!(1), node!(0)));
        let (other, seen_there): (SourceNode<u32>, SourceNode<u32>) = (n.clone(), seen.clone());
        let creator: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let made: DerivedNode<()> = there.batch(|| node!(|other| seen_there.set(*other.get())));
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

/// A node created while its only parent is disposed ends a ghost: disposal frees it, finds it
/// linked when the parent closes, or it finds the parent closed itself.
#[test]
fn a_creation_races_the_disposal_of_its_only_parent() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let p: SourceNode<u32> = scope.batch(|| node!(1));
        let parent: SourceNode<u32> = p.clone();
        let creator: loom::thread::JoinHandle<(ModelScope, DerivedNode<u32>)> = loom::thread::spawn(move || {
            let there: ModelScope = ModelScope::new();
            let orphan: DerivedNode<u32> = there.batch(|| node!(|parent| *parent.get()));
            (there, orphan)
        });
        lithia::dispose(&p);
        let (there, orphan): (ModelScope, DerivedNode<u32>) = creator.join().unwrap();
        scope.flush();
        there.flush();
        assert!(matches!(lithia::status(&orphan), Status::Ghost));
    });
}

/// A non-resilient node created, and run on the worker, while one of its parents is disposed ends
/// failed: it reruns as a surviving child, or its first run already sees the ghost.
#[test]
fn a_creation_races_the_disposal_of_one_parent() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (p, k): (SourceNode<u32>, SourceNode<u32>) = scope.batch(|| (node!(1), node!(2)));
            let (parent, live): (SourceNode<u32>, SourceNode<u32>) = (p.clone(), k.clone());
            let creator: loom::thread::JoinHandle<(ModelScope, DerivedNode<u32>)> = loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                let strict: DerivedNode<u32> = there.batch(|| node!(|parent, live| *live.get(), { resilience: NONE }));
                (there, strict)
            });
            lithia::dispose(&p);
            let (there, strict): (ModelScope, DerivedNode<u32>) = creator.join().unwrap();
            scope.flush();
            there.flush();
            let status: Status = lithia::status(&strict);
            assert!(matches!(status, Status::Failed(_)), "{status:?}");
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
            let slot: std::sync::Arc<std::sync::Mutex<Option<SourceNode<u32>>>> = Default::default();
            let out: std::sync::Arc<std::sync::Mutex<Option<SourceNode<u32>>>> = slot.clone();
            let block: SourceNode<()> = scope.batch(|| {
                let t: SourceNode<u32> = node!(1);
                node!(|t| {
                    let _ = t.get();
                });
                node!(async move {
                    *out.lock().unwrap() = Some(t);
                })
            });
            let moved: SourceNode<u32> = loop {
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
            let slot: Arc<(loom::sync::Mutex<Option<SourceNode<u32>>>, loom::sync::Condvar)> =
                Arc::new((loom::sync::Mutex::new(None), loom::sync::Condvar::new()));
            let out: Arc<(loom::sync::Mutex<Option<SourceNode<u32>>>, loom::sync::Condvar)> = slot.clone();
            let (y, z): (SourceNode<u32>, SourceNode<u32>) = scope.batch(|| {
                let t: SourceNode<u32> = node!(1);
                let y: SourceNode<u32> = node!(1);
                let z: SourceNode<u32> = node!(1);
                let e: DerivedNode<u32> = node!(|t| *t.get());
                node!(|e, y| {
                    let _ = (e.get(), y.get());
                });
                let block: SourceNode<()> = node!(async move {
                    *out.0.lock().unwrap() = Some(t);
                    out.1.notify_one();
                });
                // Keeps the block alive without anchoring it, so support lets go of `e`.
                node!(|z| {
                    let _ = (z.get(), block.get());
                });
                (y, z)
            });
            let moved: SourceNode<u32> = {
                let mut guard: loom::sync::MutexGuard<'_, Option<SourceNode<u32>>> = slot.0.lock().unwrap();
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
        let (p, c): (SourceNode<u32>, DerivedNode<u32>) = scope.batch(|| {
            let p: SourceNode<u32> = node!(1);
            let c: DerivedNode<u32> = node!(|p| *p.get());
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
            let (s, trigger): (SourceNode<u32>, SourceNode<u32>) = scope.batch(|| {
                let s: SourceNode<u32> = node!(1);
                let trigger: SourceNode<u32> = node!(0);
                let m: DerivedNode<u32> = node!(|s| *s.get());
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

/// `m`'s last handle drops while a body on the worker anchors `m` again, so its count may fall to zero
/// and then rise from it. `w`, which only `m`'s anchor supports, ends held by support: never let go,
/// or held again by the rise. A body's read-only capture keeps `w` alive meanwhile (spec §10.1).
#[test]
fn a_rise_from_zero_races_a_fall() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let slot: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let kept: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = slot.clone();
            let (m, go, keeper_input): (DerivedNode<u32>, SourceNode<bool>, SourceNode<u32>) = scope.batch(|| {
                let s: SourceNode<u32> = node!(1);
                let m: DerivedNode<u32> = node!(|s| *s.get());
                let w: DerivedNode<()> = node!(|m| {
                    let _ = m.get();
                });
                let keeper_input: SourceNode<u32> = node!(0);
                node!(|keeper_input| {
                    let _ = (keeper_input.get(), w.get());
                });
                let go: SourceNode<bool> = node!(false);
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
        let (p, c): (DerivedNode<u32>, DerivedNode<u32>) = scope.batch(|| {
            let s: SourceNode<u32> = node!(1);
            let p: DerivedNode<u32> = node!(|s| *s.get());
            let c: DerivedNode<u32> = node!(|p| *p.get());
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
        let (s, u): (SourceNode<u32>, SourceNode<u32>) = scope.batch(|| {
            let s: SourceNode<u32> = node!(1);
            let u: SourceNode<u32> = node!(2);
            let m: DerivedNode<u32> = node!(|s| *s.get());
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
            let (x, held): (SourceNode<u32>, std::sync::Mutex<Option<SourceNode<u32>>>) = scope.batch(|| {
                let x: SourceNode<u32> = node!(0);
                let t: SourceNode<u32> = node!(1);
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
            let (n, k): (SourceNode<i32>, SourceNode<i32>) = scope.batch(|| {
                let n: SourceNode<i32> = node!(1);
                let k: SourceNode<i32> = node!(1);
                let inv: DerivedNode<i32> = node!(|n| 100 / *n.get());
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
        let (a, b, k, seen): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) = scope.batch(|| {
            let a: SourceNode<u32> = node!(1);
            let b: SourceNode<u32> = node!(0);
            let k: SourceNode<u32> = node!(0);
            let seen: SourceNode<u32> = node!(0);
            node!(|b, k| {
                let _ = k.get();
                seen.set(*b.get());
            });
            (a, b, k, seen)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(k));
        let from_a: SourceNode<u32> = a.clone();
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
        let (rates, input, price): (SourceNode<u32>, SourceNode<u32>, DerivedNode<u32>) = scope.batch(|| {
            let rates: SourceNode<u32> = node!(2);
            let input: SourceNode<u32> = node!(3);
            let price: DerivedNode<u32> = node!(|input, rates| *input.get() * *rates.get()).scoped();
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

/// A loop `s → d → w ⇒ s` loses its last anchor on the main thread, whose trial races a body on the
/// worker that anchors `d` again. The trial sees the rise, or lets go and the rise holds again what
/// it reaches: `w`, which a capture keeps in memory meanwhile, ends held by support (spec §10.1).
#[test]
fn a_trial_races_an_anchor_s_return() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let slot: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let kept: Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>> = slot.clone();
            let (s, go, keeper_input): (SourceNode<u32>, SourceNode<bool>, SourceNode<u32>) = scope.batch(|| {
                let s: SourceNode<u32> = node!(1, { equals: lithia::eq });
                let d: DerivedNode<u32> = node!(|s| *s.get());
                let w: DerivedNode<()> = node!(|d| {
                    if *d.get() > 5 {
                        s.set(5);
                    }
                });
                let keeper_input: SourceNode<u32> = node!(0);
                node!(|keeper_input| {
                    let _ = (keeper_input.get(), w.get());
                });
                let go: SourceNode<bool> = node!(false);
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
            let (s, go): (SourceNode<u32>, SourceNode<bool>) = scope.batch(|| {
                let s: SourceNode<u32> = node!(1, { equals: lithia::eq });
                let d: DerivedNode<u32> = node!(|s| *s.get());
                node!(|d| {
                    if *d.get() > 5 {
                        s.set(5);
                    }
                });
                let go: SourceNode<bool> = node!(false);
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
        let (a, b): (SourceNode<u32>, SourceNode<u32>) = scope.batch(|| {
            let a: SourceNode<u32> = node!(0, { equals: lithia::eq });
            let b: SourceNode<u32> = node!(0, { equals: lithia::eq });
            let (from_a, to_b): (SourceNode<u32>, SourceNode<u32>) = (a.clone(), b.clone());
            node!(move |from_a| to_b.set(*from_a.get()));
            let (from_b, to_a): (SourceNode<u32>, SourceNode<u32>) = (b.clone(), a.clone());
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

/// The absorbed rise (the lifetimes model's `MCReturnCounted`): the main thread's crossing of `a` raises
/// it for the worker's rise, which must not return before `e`, below it, is in line, or `y`'s fall frees
/// `c`, an effect on `e` and `y` that `a`'s anchor still reaches. The rise walks down first (spec §10.1).
#[test]
fn an_absorbed_rise_finishes_the_cascade_below_it() {
    // The main thread drops `a`'s last handle in an operation the gate holds open, so its crossing waits,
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
            let y_slot: Arc<loom::sync::Mutex<Option<SourceNode<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
            let (kept, y_kept): (
                Arc<loom::sync::Mutex<Option<lithia::Accessor<u32>>>>,
                Arc<loom::sync::Mutex<Option<SourceNode<u32>>>>,
            ) = (slot.clone(), y_slot.clone());
            let (go, trigger): (SourceNode<bool>, SourceNode<u32>) = scope.batch(|| {
                let s: SourceNode<u32> = node!(1);
                let a: DerivedNode<u32> = node!(|s| *s.get());
                let e: DerivedNode<u32> = node!(|a| *a.get());
                let y: SourceNode<u32> = node!(0);
                node!(|e, y| {
                    let _ = (e.get(), y.get());
                });
                *y_kept.lock().unwrap() = Some(y);
                let go: SourceNode<bool> = node!(false);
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
                let from_s: SourceNode<u32> = s.clone();
                let z: DerivedNode<u32> = node!(move |from_s| {
                    let _ = &between;
                    *from_s.get()
                });
                let trigger: SourceNode<u32> = node!(0);
                let gate: Gate<(DerivedNode<u32>, DerivedNode<u32>)> = Gate { held: Some((a, z)), dropped, released };
                let watched: SourceNode<u32> = trigger.clone();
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

/// Two loops lose their anchors on two threads, `x ⇄ z` writing into `a ⇄ b` and nothing back. A trial
/// from `a` keeps its loop, which `x`'s side still writes; a trial from `x` meets it, and if it is the
/// younger it hands its candidates over, so the older tries them once it is done (spec §10.1).
#[test]
fn a_younger_trial_hands_over_a_loop_beyond_the_older_one() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b, x, z): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) = scope.batch(|| {
            let a: SourceNode<u32> = node!(0, { equals: lithia::eq });
            let b: SourceNode<u32> = node!(0, { equals: lithia::eq });
            let x: SourceNode<u32> = node!(0, { equals: lithia::eq });
            let z: SourceNode<u32> = node!(0, { equals: lithia::eq });
            let (from_a, to_b): (SourceNode<u32>, SourceNode<u32>) = (a.clone(), b.clone());
            node!(move |from_a| to_b.set(*from_a.get()));
            let (from_b, to_a): (SourceNode<u32>, SourceNode<u32>) = (b.clone(), a.clone());
            node!(move |from_b| to_a.set(*from_b.get()));
            let (from_x, to_z, also_a): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) =
                (x.clone(), z.clone(), a.clone());
            node!(move |from_x| {
                to_z.set(*from_x.get());
                also_a.set(*from_x.get());
            });
            let (from_z, to_x): (SourceNode<u32>, SourceNode<u32>) = (z.clone(), x.clone());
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
