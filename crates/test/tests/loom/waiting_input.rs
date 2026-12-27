// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Input that waits for a run which awaits: its entry settles at once, and the node reruns on it once that run has
//! emitted or ended. The entry meets the run's polls, further input, a reflow and a disposal in every order (spec §7.2,
//! §7.3 item 4, §11.3).

use super::*;
use std::sync::Mutex as StdMutex;
use std::task::{Context, Poll, Waker};

/// Shut until it is opened, for good; what awaits it stays parked, where `WaitFor` would be polled again. `std`'s lock,
/// as it decides nothing loom should reorder: a body polled as it opens sees it open or is woken.
#[derive(Clone, Default)]
struct Gate(std::sync::Arc<StdMutex<(bool, Vec<Waker>)>>);

impl Gate {
    fn open(&self) {
        let waiting: Vec<Waker> = {
            let mut gate: std::sync::MutexGuard<'_, (bool, Vec<Waker>)> = self.0.lock().unwrap();
            gate.0 = true;
            std::mem::take(&mut gate.1)
        };
        for waker in waiting {
            waker.wake();
        }
    }

    fn passed(&self) -> Passed {
        Passed(self.clone())
    }
}

/// Ready once its gate is open.
struct Passed(Gate);

impl std::future::Future for Passed {
    type Output = ();

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut gate: std::sync::MutexGuard<'_, (bool, Vec<Waker>)> = self.0.0.lock().unwrap();
        if gate.0 {
            return Poll::Ready(());
        }
        gate.1.push(cx.waker().clone());
        Poll::Pending
    }
}

/// What bodies noted, in order.
type Notes = std::sync::Arc<StdMutex<Vec<u32>>>;

fn all(notes: &Notes) -> Vec<u32> {
    notes.lock().unwrap().clone()
}

/// An async node that publishes its input once its gate is open, and a child that notes what it sees.
struct Waited {
    scope: ModelScope,
    gate: Gate,
    input: SourceHandle<u32>,
    slow: DerivedHandle<u32>,
    starts: Notes,
    seen: Notes,
    _child: DerivedHandle<()>,
}

impl Waited {
    /// Its run at 1 has taken over from the one at 0 and is still queued.
    fn queued() -> Waited {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let (starts, seen): (Notes, Notes) = (Notes::default(), Notes::default());
        let (input, slow, child): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(0);
            let slow: DerivedHandle<u32> = node!(async |input| {
                let value: u32 = *input.get();
                starts.lock().unwrap().push(value);
                gate.passed().await;
                value
            });
            let child: DerivedHandle<()> = node!(|slow| seen.lock().unwrap().push(*slow.get()));
            (input, slow, child)
        });
        scope.flush();
        scope.batch(|| input.set(1));
        assert!(model::run_one(), "the superseded run stops, and queues the one that takes over");
        Waited { scope, gate, input, slow, starts, seen, _child: child }
    }

    /// Its run at 1 has taken over from the one at 0, released, and awaits the gate.
    fn protected() -> Waited {
        let waited: Waited = Waited::queued();
        waited.scope.flush();
        assert_eq!(all(&waited.starts), [0, 1]);
        waited
    }

    /// Every run has ended: the node ends on its input, each value started and seen once, in the order written.
    fn check_at_rest(&self) {
        self.scope.settle(&self.slow);
        let last: u32 = *self.input.get();
        assert_eq!(*self.slow.get(), last, "input that waited was lost: {:?}", all(&self.starts));
        for (what, notes) in [("started", &self.starts), ("seen", &self.seen)] {
            let noted: Vec<u32> = all(notes);
            assert_eq!(noted.last(), Some(&last), "{what}: {noted:?}");
            assert!(noted.is_sorted(), "{what} out of order: {noted:?}");
        }
    }
}

/// The protected run ends on another thread as input comes that waits for it: the input settles or finds the run gone,
/// and the node reruns on it either way.
#[test]
fn input_that_waits_reruns_the_node_as_the_run_it_waits_for_ends() {
    check(|| {
        let waited: Waited = Waited::protected();
        let gate: Gate = waited.gate.clone();
        let poller: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        waited.scope.batch(|| waited.input.set(2));
        waited.scope.flush();
        poller.join().unwrap();
        waited.check_at_rest();
    });
}

/// Two writes wait for one protected run, and settle side by side; the one rerun they come to takes the last.
#[test]
fn writes_that_wait_side_by_side_come_to_one_rerun() {
    check(|| {
        let waited: Waited = Waited::protected();
        let input: SourceHandle<u32> = waited.input.clone();
        let other: loom::thread::JoinHandle<bool> = loom::thread::spawn(move || {
            let scope: ModelScope = ModelScope::new();
            scope.batch(|| input.set(3));
            scope.settled()
        });
        waited.scope.batch(|| waited.input.set(2));
        assert!(other.join().unwrap() && waited.scope.settled(), "`flush` waits while the run awaits");
        assert_eq!(all(&waited.starts), [0, 1]);
        waited.gate.open();
        waited.check_at_rest();
        assert_eq!(all(&waited.starts), [0, 1, *waited.input.get()]);
    });
}

/// Input comes due while the run that took over is in its first poll, which has yet to release: it settles with that
/// poll if it came before the release, or at once.
#[test]
fn input_that_waits_out_a_first_poll_settles_with_its_release() {
    check(|| {
        let waited: Waited = Waited::queued();
        let poller: loom::thread::JoinHandle<()> = loom::thread::spawn(|| {
            let _: bool = model::run_one();
        });
        waited.scope.batch(|| waited.input.set(2));
        waited.scope.flush();
        poller.join().unwrap();
        waited.scope.flush();
        assert!(waited.scope.settled());
        waited.gate.open();
        waited.check_at_rest();
    });
}

/// The run that took over emits and awaits for good, as input comes that waits for it: that supersedes it once the poll
/// that emitted has released.
#[test]
fn input_that_waits_supersedes_the_run_as_its_poll_emits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let (input, host) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(0);
            let host = node!(async |input| (out: u32 { init: 0 }) {
                let value: u32 = *input.get();
                gate.passed().await;
                emit { out: value };
                std::future::pending::<()>().await;
            });
            (input, host)
        });
        scope.flush();
        scope.batch(|| input.set(1));
        scope.flush();
        let poller: loom::thread::JoinHandle<()> = {
            let gate: Gate = gate.clone();
            loom::thread::spawn(move || {
                gate.open();
                let _: bool = model::run_one();
            })
        };
        scope.batch(|| input.set(2));
        scope.flush();
        poller.join().unwrap();
        while model::run_one() {}
        assert!(scope.settled());
        assert_eq!(*host.out.get(), 2, "the input that waited came to nothing");
        lithia::dispose(&host);
        scope.flush();
    });
}

/// The node is disposed of as input comes that waits for its run, or as that run ends and reruns it on such input: every
/// propagation window settles, its surviving child waiting for no ghost, and nothing runs for the node afterwards.
#[test]
fn a_disposal_drops_input_that_waits() {
    for ends in [false, true] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let gate: Gate = Gate::default();
            let starts: Notes = Notes::default();
            let (input, slow, _child): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>) =
                scope.batch(|| {
                    let (input, beside): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(0));
                    let slow: DerivedHandle<u32> = node!(
                        async |input| {
                            let value: u32 = *input.get();
                            starts.lock().unwrap().push(value);
                            gate.passed().await;
                            value
                        },
                        { disposed: PEND },
                    );
                    let child: DerivedHandle<u32> = node!(|slow, beside| *slow.get() + *beside.get());
                    (input, slow, child)
                });
            scope.flush();
            scope.batch(|| input.set(1));
            scope.flush();
            if ends {
                scope.batch(|| input.set(2));
                assert!(scope.settled());
            }
            let disposer: loom::thread::JoinHandle<()> = loom::thread::spawn(move || lithia::dispose(&slow));
            if ends {
                gate.open();
                let _: bool = model::run_one();
            } else {
                scope.batch(|| input.set(2));
            }
            disposer.join().unwrap();
            gate.open();
            while model::run_one() {}
            assert!(scope.settled(), "a propagation window the node left never settles");
            let before: Vec<u32> = all(&starts);
            scope.batch(|| input.set(4));
            scope.flush();
            assert_eq!(all(&starts), before, "a disposed node ran");
        });
    }
}

/// A reflow waits for a run that a write supersedes, or that ends: one more run serves both, or one each.
#[test]
fn a_reflow_that_waits_meets_a_write_that_supersedes_the_run() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let starts: Notes = Notes::default();
        let (input, slow): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(0);
            let slow: DerivedHandle<u32> = node!(async |input| {
                let value: u32 = *input.get();
                starts.lock().unwrap().push(value);
                gate.passed().await;
                value
            });
            (input, slow)
        });
        scope.flush();
        let reflowed: ModelScope = ModelScope::new();
        let reflowing: loom::thread::JoinHandle<()> = {
            let (reflowed, slow): (ModelScope, DerivedHandle<u32>) = (reflowed.clone(), slow.clone());
            loom::thread::spawn(move || reflowed.batch(|| lithia::reflow(&slow)))
        };
        scope.batch(|| input.set(1));
        scope.flush();
        reflowing.join().unwrap();
        scope.flush();
        assert!(reflowed.settled(), "the reflow's `flush` waits while the run awaits");
        gate.open();
        scope.settle(&slow);
        assert_eq!(*slow.get(), 1);
        let started: Vec<u32> = all(&starts);
        assert!([&[0, 1][..], &[0, 1, 1]].contains(&started.as_slice()), "{started:?}");
    });
}

/// Support lets go of the node in the last poll of the run its input waits for, and a worker takes up the rerun as the
/// task ending that run still holds the node: nothing starts, and the node is freed (spec §7.2, Creator order).
#[test]
fn a_node_support_lets_go_of_drops_input_that_waits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let starts: Notes = Notes::default();
        let last: std::sync::Arc<StdMutex<Option<SourceHandle<u32>>>> = std::sync::Arc::default();
        let (input, price, slow): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<()>) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(0);
            let price: SourceHandle<u32> = node!(0).scoped();
            let slow: DerivedHandle<()> = node!(async |input, price| {
                let value: u32 = *input.get() + *price.get();
                starts.lock().unwrap().push(value);
                gate.passed().await;
                let last: Option<SourceHandle<u32>> = last.lock().unwrap().take();
                drop(last);
            });
            (input, price, slow)
        });
        scope.flush();
        // The run at 1 takes over from the one at 0; 2 waits for it.
        for value in [1, 2] {
            scope.batch(|| input.set(value));
            scope.flush();
        }
        assert_eq!(all(&starts), [0, 1]);
        let task: model::TaskReference = model::task_reference(&slow);
        drop(slow);
        *last.lock().unwrap() = Some(price);
        gate.open();
        assert!(model::run_one(), "the run ends, and queues the rerun its input waits for");
        scope.flush();
        drop(task);
        assert!(scope.settled(), "a propagation window the node left never settles");
        assert_eq!(all(&starts), [0, 1], "it ran on input that waited, let go of before");
        assert_eq!(scope.live(), 1, "only the input is left");
        drop(input);
    });
}
