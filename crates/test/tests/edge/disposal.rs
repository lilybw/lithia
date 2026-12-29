// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `dispose` leaves to the children of a node and to the outputs of a host-node: neither an item nor a change, it
//! reruns none, and the last change before it reaches every child (spec §10.4, §10.5).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{Changes, DerivedHandle, Metadata, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

use super::drops::Flags;

/// Where a body leaves the node it made.
pub(super) type Made = Arc<Mutex<Option<DerivedHandle<u32>>>>;

/// What a body calls to dispose of its own node, once it is there.
type Ends = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

pub(super) fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

pub(super) fn state_of(node: &impl Metadata) -> State {
    *node.state().get()
}

fn message_of(node: &impl Metadata) -> Option<String> {
    (*node.error().get()).as_ref().map(|error: &Arc<lithia::Failure>| error.message.clone())
}

/// A counter, and the clone a body moves in.
pub(super) fn counter() -> (Arc<AtomicU32>, Arc<AtomicU32>) {
    let runs: Arc<AtomicU32> = Arc::default();
    (runs.clone(), runs)
}

/// Each child runs on the value set last before the disposal, once, and those below it on what that gave.
#[lithia::test]
async fn the_last_change_before_a_disposal_reaches_every_child() {
    let (x, k): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(10));
    let (runs, in_child): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let alone: DerivedHandle<u32> = node!(|x| {
        in_child.fetch_add(1, Ordering::SeqCst);
        *x.get() * 2
    });
    let below: DerivedHandle<u32> = node!(|alone| *alone.get() + 1);
    let both: DerivedHandle<u32> = node!(|x, k| *x.get() + *k.get());
    lithia::flush().await;
    x.set(5);
    lithia::dispose(&x);
    lithia::flush().await;
    assert_eq!((*alone.get(), *below.get(), *both.get()), (10, 11, 15));
    assert_eq!(count(&runs), 2, "the disposal is no change of its own");
    assert_eq!((state_of(&alone), state_of(&below), state_of(&both)), (State::Ready, State::Ready, State::Ready));
}

/// A run under way as its parent is disposed of still reads the value it runs on, also past an `.await`.
#[lithia::test]
async fn a_run_under_way_reads_its_disposed_parent_to_its_end() {
    let x: SourceHandle<u32> = node!(1);
    let waits: Arc<Notify> = Arc::default();
    let started: Arc<AtomicU32> = Arc::default();
    let starts: Arc<AtomicU32> = started.clone();
    let wakes: Arc<Notify> = waits.clone();
    let child: DerivedHandle<u32> = node!(async |x| {
        starts.fetch_add(1, Ordering::SeqCst);
        wakes.notified().await;
        *x.get()
    });
    until(|| count(&started) == 1).await;
    waits.notify_one();
    lithia::testing::settled(&child).await;
    x.set(5);
    until(|| count(&started) == 2).await;
    lithia::dispose(&x);
    assert!(x.try_get().is_err(), "outside the child's run it is gone");
    waits.notify_one();
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), state_of(&child), count(&started)), (5, State::Ready, 2));
}

/// A child at rest keeps its value; another parent's change reruns it, and it fails where it reads the ghost.
#[lithia::test]
async fn a_child_at_rest_keeps_its_value_until_another_parent_changes() {
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2));
    let sum: DerivedHandle<u32> = node!(|a, b| *a.get() + *b.get());
    lithia::flush().await;
    lithia::dispose(&a);
    lithia::flush().await;
    assert_eq!((*sum.get(), state_of(&sum)), (3, State::Ready));
    b.set(5);
    lithia::flush().await;
    assert_eq!((*sum.get(), state_of(&sum)), (3, State::Failed));
}

/// Under `resilience: NONE` a child fails as its first parent goes, under `PARTIAL` with the last.
#[lithia::test]
async fn a_childs_resilience_says_whether_a_disposal_fails_it() {
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2));
    let none: DerivedHandle<u32> = node!(|a, b| *a.get() + *b.get(), { resilience: NONE });
    let partial: DerivedHandle<u32> = node!(|a, b| *a.get() + *b.get(), { resilience: PARTIAL });
    let complete: DerivedHandle<u32> = node!(|a, b| *a.get() + *b.get());
    lithia::flush().await;
    lithia::dispose(&a);
    lithia::flush().await;
    assert_eq!([state_of(&none), state_of(&partial), state_of(&complete)], [State::Failed, State::Ready, State::Ready]);
    lithia::dispose(&b);
    lithia::flush().await;
    assert_eq!(
        [state_of(&none), state_of(&partial), state_of(&complete)],
        [State::Failed, State::Failed, State::Ready]
    );
    assert_eq!((*none.get(), *partial.get(), *complete.get()), (3, 3, 3));
}

/// A node none of whose parents can change is a constant: it lets go of its body, ends the streams of its value and
/// reruns for nothing, and what its last run made goes on.
#[lithia::test]
async fn a_node_whose_parents_are_all_gone_is_a_constant() {
    let (x, live): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let captured: Arc<AtomicBool> = Arc::default();
    let held: Arc<Flags> = Arc::new(Flags(captured.clone()));
    let (runs, in_child): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let seen: Arc<AtomicU32> = Arc::default();
    let sees: Arc<AtomicU32> = seen.clone();
    let reads: SourceHandle<u32> = live.clone();
    let child: DerivedHandle<u32> = node!(|x| {
        let _held: &Arc<Flags> = held;
        in_child.fetch_add(1, Ordering::SeqCst);
        let sees: Arc<AtomicU32> = sees.clone();
        let _ = node!(|reads| sees.store(*reads.get(), Ordering::SeqCst));
        *x.get()
    });
    drop(held); // the body has its own clone
    let below: DerivedHandle<u32> = node!(|child| *child.get());
    lithia::flush().await;
    let (mut values, mut of_below): (Changes<u32>, Changes<u32>) = (child.changes(), below.changes());
    x.set(2);
    lithia::dispose(&x);
    let mut last: (u32, u32) = (0, 0);
    while let Some(value) = values.next().await {
        last.0 = *value;
    }
    while let Some(value) = of_below.next().await {
        last.1 = *value;
    }
    assert_eq!(last, (2, 2), "the streams end after the last value");
    until(|| captured.load(Ordering::SeqCst)).await;
    lithia::reflow(&child);
    lithia::flush().await;
    assert_eq!((count(&runs), *child.get(), state_of(&child)), (2, 2, State::Ready));
    live.set(9);
    lithia::flush().await;
    assert_eq!(count(&seen), 9, "what the constant's last run made runs on");
    let mut again: Changes<u32> = child.changes();
    assert!(again.next().await.is_none(), "a constant's value changes no more");
}

/// A chain at rest is constant all the way down once its only source is disposed of, though nothing in it runs again.
#[lithia::test]
async fn a_chain_at_rest_is_constant_at_once_all_the_way_down() {
    let x: SourceHandle<u32> = node!(1);
    let child: DerivedHandle<u32> = node!(|x| *x.get());
    let below: DerivedHandle<u32> = node!(|child| *child.get() + 1);
    lithia::flush().await;
    let mut of_below: Changes<u32> = below.changes();
    lithia::dispose(&x);
    while of_below.next().await.is_some() {}
    assert_eq!((*child.get(), *below.get()), (1, 2), "each keeps its value");
}

/// A load a child's last run handed over still lands, and only then is the child a constant.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_child_with_a_load_under_way_is_a_constant_once_it_has_landed() {
    let x: SourceHandle<u32> = node!(1);
    let go_on: Arc<Notify> = Arc::default();
    let waits: Arc<Notify> = go_on.clone();
    let child: DerivedHandle<u32> = node!(|x| {
        let (waits, x): (Arc<Notify>, u32) = (waits.clone(), *x.get());
        emit {
            node: async move {
                waits.notified().await;
                x + 1
            },
        }
    });
    let mut values: Changes<u32> = child.changes();
    lithia::flush().await;
    lithia::dispose(&x);
    lithia::flush().await;
    assert_eq!(state_of(&child), State::Pending);
    go_on.notify_one();
    let mut last: Option<u32> = None;
    while let Some(value) = values.next().await {
        last = Some(*value);
    }
    assert_eq!((last, *child.get(), state_of(&child)), (Some(2), 2, State::Ready));
}

/// A chain that nothing holds passes the last change down before it goes, and the value goes with the last that needed it.
#[lithia::test]
async fn an_unheld_chain_runs_on_the_last_change_and_goes() {
    let before: usize = lithia::testing::live_nodes().await;
    let x: SourceHandle<u32> = node!(1);
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
    {
        let doubled: DerivedHandle<u32> = node!(|x| *x.get() * 2);
        let plus: DerivedHandle<u32> = node!(|doubled| *doubled.get() + 1);
        let _ = node!(|plus| sees.lock().unwrap().push(*plus.get()));
    }
    lithia::flush().await;
    x.set(5);
    lithia::dispose(&x);
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), [3, 11]);
    assert_eq!(lithia::testing::live_nodes().await, before);
}

/// The same where the node above is done with the last change, and only one below it is still running on it.
#[lithia::test]
async fn an_unheld_chain_passes_the_last_change_on_from_wherever_it_is() {
    let before: usize = lithia::testing::live_nodes().await;
    let x: SourceHandle<u32> = node!(1);
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
    let (go_on, started): (Arc<Notify>, Arc<AtomicU32>) = Default::default();
    let (waits, starts): (Arc<Notify>, Arc<AtomicU32>) = (go_on.clone(), started.clone());
    {
        let doubled: DerivedHandle<u32> = node!(|x| *x.get() * 2);
        let halved: DerivedHandle<u32> = node!(|doubled| *doubled.get() / 2);
        let plus: DerivedHandle<u32> = node!(async |halved| {
            starts.fetch_add(1, Ordering::SeqCst);
            waits.notified().await;
            *halved.get() + 1
        });
        let _ = node!(|plus| sees.lock().unwrap().push(*plus.get()));
    }
    go_on.notify_one();
    until(|| seen.lock().unwrap().last() == Some(&2)).await;
    x.set(5);
    until(|| count(&started) == 2).await;
    lithia::dispose(&x);
    go_on.notify_one();
    until(|| seen.lock().unwrap().last() == Some(&6)).await;
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, before);
}

/// Under `disposed: FAIL` a node's value drops once no child has yet to run on it.
#[lithia::test]
async fn a_disposed_nodes_value_drops_with_the_last_child_to_run_on_it() {
    let dropped: Arc<AtomicBool> = Arc::default();
    let x: SourceHandle<Flags> = node!(Flags(Arc::default()));
    let (go_on, started): (Arc<Notify>, Arc<AtomicU32>) = Default::default();
    let (waits, starts): (Arc<Notify>, Arc<AtomicU32>) = (go_on.clone(), started.clone());
    let child: DerivedHandle<bool> = node!(async |x| {
        starts.fetch_add(1, Ordering::SeqCst);
        waits.notified().await;
        x.get().0.load(Ordering::SeqCst)
    });
    go_on.notify_one();
    lithia::testing::settled(&child).await;
    x.set(Flags(dropped.clone()));
    until(|| count(&started) == 2).await;
    lithia::dispose(&x);
    lithia::flush().await;
    assert!(!dropped.load(Ordering::SeqCst), "the child has yet to read it");
    go_on.notify_one();
    lithia::testing::settled(&child).await;
    until(|| dropped.load(Ordering::SeqCst)).await;
    assert!(!*child.get());
}

/// A keyed node its creator still holds is no constant: the creator may refresh it.
#[lithia::test]
async fn a_keyed_child_of_a_disposed_node_is_refreshed_by_its_creator() {
    let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(10, { disposed: MASK }));
    let made: Made = Arc::default();
    let (makes, reads): (Made, SourceHandle<u32>) = (made.clone(), x.clone());
    let _maker: DerivedHandle<()> = node!(|n| {
        let value: u32 = *n.get();
        let child: DerivedHandle<u32> = node!(|reads| *reads.get() + value, { key: 0 });
        *makes.lock().unwrap() = Some(child);
    });
    lithia::flush().await;
    let child: DerivedHandle<u32> = made.lock().unwrap().clone().expect("the body ran");
    lithia::dispose(&x);
    lithia::flush().await;
    n.set(2);
    lithia::flush().await;
    assert_eq!(*child.get(), 12);
}

/// The outputs of a disposed host-node go on: their readers stay, and what is loaded for them lands.
#[lithia::test]
async fn the_outputs_of_a_disposed_host_node_go_on() {
    let n: SourceHandle<u32> = node!(1);
    let go_on: Arc<Notify> = Arc::default();
    let waits: Arc<Notify> = go_on.clone();
    let host = node!(|n| (now: u32, later: u32) {
        let (waits, n): (Arc<Notify>, u32) = (waits.clone(), *n.get());
        emit {
            now: n,
            later: async move {
                waits.notified().await;
                n + 1
            }
        };
    });
    let (runs, in_reader): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let reader: DerivedHandle<u32> = node!(|host.now, host.later| {
        in_reader.fetch_add(1, Ordering::SeqCst);
        *host.now.get() + *host.later.get()
    });
    lithia::flush().await;
    let before: u32 = count(&runs);
    lithia::dispose(&host);
    lithia::flush().await;
    assert_eq!((count(&runs), state_of(&host.now), state_of(&host.later)), (before, State::Ready, State::Pending));
    go_on.notify_one();
    until(|| state_of(&host.later) == State::Ready).await;
    lithia::testing::settled(&reader).await;
    assert_eq!(*reader.get(), 3);
    n.set(7);
    lithia::flush().await;
    assert_eq!((*reader.get(), *host.node.state().get()), (3, State::Ghost), "a disposed body ran");
}

/// A load its block handed to an output is the output's own, though the host-node goes before it was first polled.
#[lithia::test]
async fn a_host_node_disposed_of_at_once_leaves_its_outputs_their_loads() {
    let dropped: Arc<AtomicBool> = Arc::default();
    let own: Flags = Flags(dropped.clone());
    let host = node!((a: u32) {
        emit {
            node: async move {
                let _held: Flags = own;
                std::future::pending::<u32>().await
            },
            a: async { 7 },
        }
    });
    let reader: DerivedHandle<u32> = node!(|host.a| *host.a.get() + 1);
    lithia::dispose(&host);
    lithia::flush().await;
    assert!(dropped.load(Ordering::SeqCst), "a load of a disposed node goes on");
    assert_eq!((*host.a.get(), state_of(&host.a)), (7, State::Ready));
    assert_eq!((*reader.get(), state_of(&reader)), (8, State::Ready));
}

/// What a body emitted before its host-node was disposed of, here by the body itself, reaches the outputs' readers.
#[lithia::test]
async fn what_landed_in_an_output_before_the_disposal_reaches_its_readers() {
    let n: SourceHandle<u32> = node!(1);
    let ends_itself: Ends = Arc::default();
    let ends: Ends = ends_itself.clone();
    let host = node!(|n| (before: u32, after: u32) {
        emit { before: *n.get() };
        if let Some(dispose) = ends.lock().unwrap().take() {
            dispose();
        }
        emit { after: *n.get() };
    });
    let reader: DerivedHandle<(u32, u32)> = node!(|host.before, host.after| (*host.before.get(), *host.after.get()));
    lithia::flush().await;
    assert_eq!(*reader.get(), (1, 1));
    let (before, after): (DerivedHandle<u32>, DerivedHandle<u32>) = (host.before.clone(), host.after.clone());
    *ends_itself.lock().unwrap() = Some(Box::new(move || lithia::dispose(&host)));
    n.set(2);
    lithia::flush().await;
    assert_eq!((*before.get(), *after.get()), (2, 1));
    assert_eq!((*reader.get(), state_of(&reader)), ((2, 1), State::Ready));
}

/// Under `disposed: MASK` an output that had failed with its host-node, and lost nothing, is as it was again; under `FAIL`
/// it fails, and loses what it awaited.
#[lithia::test]
async fn an_outputs_resilience_says_whether_its_hosts_disposal_fails_it() {
    let n: SourceHandle<u32> = node!(1);
    let masked = node!(|n| (y { init: 0u32, resilience: NONE }) {
        assert!(*n.get() != 0, "zero");
        emit { y: 4 };
    }, { disposed: MASK });
    let failing = node!((y { init: 0u32, resilience: NONE }, z { init: 0u32 }) {});
    let of_y: DerivedHandle<u32> = node!(|failing.y| *failing.y.get(), { resilience: NONE });
    failing.y.load(std::future::pending::<u32>());
    failing.z.load(async { 3 });
    lithia::flush().await;
    n.set(0);
    lithia::flush().await;
    assert_eq!(state_of(&masked.y), State::Failed);
    lithia::dispose(&masked);
    lithia::dispose(&failing);
    lithia::flush().await;
    assert_eq!((state_of(&masked.y), *masked.y.get(), message_of(&masked.y)), (State::Ready, 4, None));
    assert_eq!((state_of(&failing.y), message_of(&failing.y)), (State::Failed, Some("host disposed".to_string())));
    assert_eq!(state_of(&of_y), State::Failed, "a reader sees the output fail");
    until(|| state_of(&failing.z) == State::Ready).await;
    assert_eq!(*failing.z.get(), 3);
}
