// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Handles, disposal, leases, and a node's end racing runs (spec §10).

use super::waiting_input::{Notes, all};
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

/// A handle on a node comes on one thread as what held it goes on another: its last handle, if it is `scoped`, or the scoped
/// node it reads. Counted first, it finds the node as it stays: running on each later write, or over for them all.
fn a_handle_comes_as_its_node_is_let_go_of(scoped: bool) {
    check(move || {
        let scope: ModelScope = ModelScope::new();
        let seen: Notes = Notes::default();
        let (price, rates, total): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let (price, rates): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1).scoped(), node!(1));
            let total: DerivedHandle<u32> = node!(|price, rates| *price.get() * *rates.get());
            (price, rates, total)
        });
        if scoped {
            total.node.scope();
        }
        scope.batch(|| {
            let sees: Notes = seen.clone();
            node!(|total| sees.lock().unwrap().push(*total.get()));
        });
        scope.flush();
        // Holds nothing until it is cloned.
        let state: lithia::StateReader = total.node.state();
        let (mut total, mut price): (Option<DerivedHandle<u32>>, Option<SourceHandle<u32>>) =
            (Some(total), Some(price));
        let goes: (Option<DerivedHandle<u32>>, Option<SourceHandle<u32>>) =
            if scoped { (total.take(), None) } else { (None, price.take()) };
        drop(total);
        let falls: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(goes));
        let kept: lithia::StateReader = state.clone();
        scope.batch(|| rates.set(2));
        scope.flush();
        falls.join().unwrap();
        scope.flush();
        let goes_on: bool = all(&seen).last() == Some(&2);
        scope.batch(|| rates.set(3));
        scope.flush();
        assert_eq!(all(&seen).last(), Some(if goes_on { &3 } else { &1 }));
        drop((kept, state, rates, price));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A handle comes as the last one on a scoped node goes: it holds a node that goes on, or a constant (spec §10.1, §10.2).
#[test]
fn a_handle_comes_as_the_last_of_a_scoped_node_goes() {
    a_handle_comes_as_its_node_is_let_go_of(true);
}

/// A handle comes as the scoped node its node reads goes, which ends that one unless it is held (spec §10.1, §10.2).
#[test]
fn a_handle_comes_as_a_scoped_parent_goes() {
    a_handle_comes_as_its_node_is_let_go_of(false);
}

/// A body scopes a node it captured as the last outside handle of that node drops: what depends on it stops, whichever
/// came first (spec §10.2).
#[test]
fn a_node_is_scoped_as_its_last_handle_drops() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (price, scopes_now): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| (node!(0), node!(0)));
        scope.batch(|| {
            let _: DerivedHandle<u32> = node!(|price| *price.get());
        });
        scope.flush();
        while model::run_one() {}
        let scopes: DerivedHandle<()> = scope.batch(|| {
            let price: SourceHandle<u32> = price.clone();
            node!(|scopes_now| {
                let _ = scopes_now.get();
                price.node.scope();
            })
        });
        let runs: loom::thread::JoinHandle<()> = worker(1);
        drop(price);
        runs.join().unwrap();
        while model::run_one() {}
        scope.flush();
        // `price`, which the body captured, the body's node and what it reads.
        assert_eq!(scope.live(), 3, "the reader outlived the handles of the scoped node it depends on");
        drop(scopes);
    });
}

/// A handle comes on a reader as its last one goes: it holds the scoped node read, whose own handle goes after both
/// (spec §10.1, §10.2).
#[test]
fn a_handle_that_comes_as_the_last_goes_holds_what_the_node_reads() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: Notes = Notes::default();
        let (rates, price, total): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let rates: SourceHandle<u32> = node!(1);
            let price: DerivedHandle<u32> = node!(|rates| *rates.get());
            price.node.scope();
            let total: DerivedHandle<u32> = node!(|price| *price.get());
            let sees: Notes = seen.clone();
            node!(|total| sees.lock().unwrap().push(*total.get()));
            (rates, price, total)
        });
        scope.flush();
        let state: lithia::StateReader = total.node.state();
        let falls: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(total));
        let kept: lithia::StateReader = state.clone();
        falls.join().unwrap();
        drop(price);
        scope.batch(|| rates.set(2));
        scope.flush();
        assert_eq!(all(&seen), [1, 2]);
        drop((kept, state, rates));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// Two handles come on a reader, one of them on the thread that lets go of the last on the scoped node read through another:
/// that one goes on, though the other handle came first and is on its way still (spec §10.2, §11.4 step 1).
#[test]
fn two_handles_come_on_a_reader_as_the_scoped_node_it_reads_loses_its_last() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: Notes = Notes::default();
        let (rates, price, reader): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let rates: SourceHandle<u32> = node!(1);
            let price: DerivedHandle<u32> = node!(|rates| *rates.get()).scoped();
            let between: DerivedHandle<u32> = node!(|price| *price.get());
            let sees: Notes = seen.clone();
            let reader: DerivedHandle<()> = node!(|between| sees.lock().unwrap().push(*between.get()));
            (rates, price, reader)
        });
        scope.flush();
        // Neither holds anything until it is cloned.
        let [first, second]: [lithia::StateReader; 2] = [reader.node.state(), reader.node.state()];
        drop(reader);
        let comes: loom::thread::JoinHandle<lithia::StateReader> = loom::thread::spawn(move || first.clone());
        let kept: lithia::StateReader = second.clone();
        drop(price);
        let came: lithia::StateReader = comes.join().unwrap();
        scope.batch(|| rates.set(2));
        scope.flush();
        assert_eq!(all(&seen), [1, 2]);
        drop((kept, came, second, rates));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// Who holds a scoped node through one of its readers moves to another, on which a handle is coming already, as the last on
/// the node itself goes: it was held throughout, and goes on (spec §10.2, §11.4 step 1).
#[test]
fn a_handle_moves_from_one_reader_of_a_scoped_node_to_another_as_its_last_goes() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: Notes = Notes::default();
        let (rates, price, readers): (SourceHandle<u32>, DerivedHandle<u32>, [DerivedHandle<()>; 2]) =
            scope.batch(|| {
                let rates: SourceHandle<u32> = node!(1);
                let price: DerivedHandle<u32> = node!(|rates| *rates.get()).scoped();
                let sees: Notes = seen.clone();
                let reader: DerivedHandle<()> = node!(|price| sees.lock().unwrap().push(*price.get()));
                (rates, price.clone(), [reader, node!(|price| drop(price.get()))])
            });
        scope.flush();
        let [to, from]: [DerivedHandle<()>; 2] = readers;
        let [first, second]: [lithia::StateReader; 2] = [to.node.state(), to.node.state()];
        drop(to);
        let comes: loom::thread::JoinHandle<lithia::StateReader> = loom::thread::spawn(move || first.clone());
        let moves: loom::thread::JoinHandle<lithia::StateReader> = loom::thread::spawn(move || {
            let kept: lithia::StateReader = second.clone();
            drop(from);
            kept
        });
        drop(price);
        let held: [lithia::StateReader; 2] = [comes.join().unwrap(), moves.join().unwrap()];
        scope.batch(|| rates.set(2));
        scope.flush();
        assert_eq!(all(&seen), [1, 2]);
        drop((held, rates));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A body that holds a scoped node through one of its readers makes another and lets go of the first, as the last handle on the
/// node itself goes: it was held throughout, and goes on (spec §10.2, §11.4 step 1).
#[test]
fn a_reader_of_a_scoped_node_is_made_and_held_as_its_last_handle_goes() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: Notes = Notes::default();
        let held: Arc<std::sync::Mutex<Option<DerivedHandle<()>>>> = Arc::default();
        let (rates, go, price, maker): (SourceHandle<u32>, SourceHandle<bool>, DerivedHandle<u32>, DerivedHandle<()>) =
            scope.batch(|| {
                let (rates, go): (SourceHandle<u32>, SourceHandle<bool>) = (node!(1), node!(false));
                let price: DerivedHandle<u32> = node!(|rates| *rates.get()).scoped();
                let between: DerivedHandle<u32> = node!(|price| *price.get());
                *held.lock().unwrap() = Some(node!(|between| drop(between.get())));
                let (sees, holds): (Notes, Arc<std::sync::Mutex<Option<DerivedHandle<()>>>>) =
                    (seen.clone(), held.clone());
                let maker: DerivedHandle<()> = node!(|go| {
                    if *go.get() {
                        let sees: Notes = sees.clone();
                        let made: DerivedHandle<()> = node!(|between| sees.lock().unwrap().push(*between.get()));
                        let first: Option<DerivedHandle<()>> = holds.lock().unwrap().replace(made);
                        drop(first);
                    }
                });
                (rates, go, price, maker)
            });
        scope.flush();
        let goes: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(price));
        scope.batch(|| go.set(true));
        scope.flush();
        goes.join().unwrap();
        scope.batch(|| rates.set(2));
        scope.flush();
        assert_eq!(all(&seen), [1, 2]);
        let last: Option<DerivedHandle<()>> = held.lock().unwrap().take();
        drop((last, maker, go, rates));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A reader that alone holds a scoped node is disposed of as its last handle goes: the node ends, and another reader with it
/// (spec §10.2, §10.4).
#[test]
fn a_reader_that_holds_a_scoped_node_is_disposed_of_as_its_last_handle_goes() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (go, price, reader, maker): (SourceHandle<bool>, SourceHandle<u32>, DerivedHandle<()>, DerivedHandle<()>) =
            scope.batch(|| {
                let (go, price): (SourceHandle<bool>, SourceHandle<u32>) = (node!(false), node!(1).scoped());
                node!(|price| drop(price.get()));
                let reader: DerivedHandle<()> = node!(|price| drop(price.get()));
                let disposed: DerivedHandle<()> = reader.clone();
                let maker: DerivedHandle<()> = node!(|go| {
                    if *go.get() {
                        lithia::dispose(disposed);
                    }
                });
                (go, price, reader, maker)
            });
        scope.flush();
        drop(price);
        let goes: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(reader));
        scope.batch(|| go.set(true));
        scope.flush();
        goes.join().unwrap();
        scope.flush();
        drop((go, maker));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A handle comes on a scoped node at work as its last one goes: it goes on for good, or is over for good (spec §10.1, §10.2).
#[test]
fn a_handle_comes_on_a_scoped_node_at_work_as_its_last_goes() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (gate, seen): (Gate, Notes) = Default::default();
        let (passes, sees): (Gate, Notes) = (gate.clone(), seen.clone());
        let (rates, price): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let rates: SourceHandle<u32> = node!(1);
            let price: DerivedHandle<u32> = node!(async |rates| {
                sees.lock().unwrap().push(*rates.get());
                passes.passed().await;
                *rates.get()
            });
            (rates, price.scoped())
        });
        scope.flush();
        // Holds nothing until it is cloned.
        let state: lithia::StateReader = price.node.state();
        let goes: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(price));
        let kept: lithia::StateReader = state.clone();
        gate.open();
        scope.flush();
        goes.join().unwrap();
        scope.batch(|| rates.set(2));
        scope.flush();
        let goes_on: bool = all(&seen) == [1, 2];
        scope.batch(|| rates.set(3));
        scope.flush();
        assert_eq!(all(&seen), if goes_on { vec![1, 2, 3] } else { vec![1] });
        drop((kept, state, rates));
        scope.flush();
        assert_eq!(scope.live(), 0);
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
/// it, under the child's scheduling lock and then its parent list's, which settling takes with no other lock held.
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

/// A scoped node's last handle goes as its run is to start: the propagation window that run was for settles, run or not
/// (spec §7.2, §10.2).
#[test]
fn a_scoped_node_goes_as_its_run_is_to_start() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (input, price): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(3);
            let price: DerivedHandle<u32> = node!(|input| *input.get() + 1).scoped();
            (input, price)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(price));
        scope.batch(|| input.set(4));
        scope.flush();
        other.join().unwrap();
        scope.flush();
        assert!(scope.settled(), "a propagation window the node left never settles");
        assert_eq!(scope.live(), 1);
        drop(input);
    });
}
