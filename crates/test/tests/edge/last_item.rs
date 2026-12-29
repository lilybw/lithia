// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The last change before a disposal, which each child still runs on: whichever part was disposed of, however often, and
//! whatever holds the child back meanwhile (spec §10.4, §10.5).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::options::disposed::{self, Disposed};
use lithia::{Changes, DerivedHandle, Metadata, Readable, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

use super::disposal::{Made, count, counter, state_of};
use super::drops::Flags;

/// What a comparison of captures does, once.
type Act = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// A capture whose comparison runs an action, as any user's `PartialEq` may.
#[derive(Clone)]
struct ActsAsCompared {
    label: u32,
    act: Act,
    /// Counts the copies left.
    _counted: Arc<()>,
}

impl PartialEq for ActsAsCompared {
    fn eq(&self, other: &ActsAsCompared) -> bool {
        let act: Option<Box<dyn FnOnce() + Send>> = self.act.lock().unwrap().take();
        if let Some(act) = act {
            act();
        }
        self.label == other.label
    }
}

/// What a disposed node may show; its children run on its last change under each.
const EVERY_DISPOSED: [Disposed; 3] = [disposed::FAIL, disposed::MASK, disposed::PEND];

/// The last change of an output reaches its children as that of a node does.
#[lithia::test]
async fn the_last_change_of_an_output_reaches_every_child() {
    for shows in EVERY_DISPOSED {
        let host = node!((y: u32 { disposed: shows }, z: u32) { emit { y: 1, z: 1 }; });
        let (runs, in_child): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
        let child: DerivedHandle<u32> = node!(|host.y| {
            in_child.fetch_add(1, Ordering::SeqCst);
            *host.y.get() * 10
        });
        let both: DerivedHandle<u32> = node!(|host.y, host.z| *host.y.get() + *host.z.get());
        lithia::flush().await;
        host.y.set(5);
        lithia::dispose(&host.y);
        lithia::flush().await;
        assert_eq!((*child.get(), state_of(&child), count(&runs)), (50, State::Ready, 2), "{shows:?}");
        assert_eq!((*both.get(), state_of(&both)), (6, State::Ready), "{shows:?}");
    }
}

/// Disposing of a node or an output again does nothing: the last change it had still reaches its children.
#[lithia::test]
async fn a_second_disposal_does_nothing() {
    for shows in EVERY_DISPOSED {
        let x: SourceHandle<u32> = node!(1, { disposed: shows });
        let host = node!((y: u32 { disposed: shows }) { emit { y: 1 }; });
        let child: DerivedHandle<u32> = node!(|x, host.y| *x.get() * 10 + *host.y.get());
        lithia::flush().await;
        x.set(5);
        host.y.set(7);
        for _ in 0..2 {
            lithia::dispose(&x);
            lithia::dispose(&host.y);
        }
        lithia::flush().await;
        assert_eq!((*child.get(), state_of(&child)), (57, State::Ready), "{shows:?}");
    }
}

/// A child that a parent's failure holds back runs on the last change of another as that parent recovers.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_child_held_back_by_a_failure_runs_on_the_last_change_once_that_is_over() {
    for shows in EVERY_DISPOSED {
        let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1, { disposed: shows }));
        let failing: DerivedHandle<u32> = node!(|n| 100 / *n.get());
        let partial: DerivedHandle<u32> = node!(|failing, x| *failing.get() + *x.get(), { resilience: PARTIAL });
        let none: DerivedHandle<u32> = node!(|failing, x| *failing.get() + *x.get(), { resilience: NONE });
        lithia::flush().await;
        n.set(0);
        x.set(5);
        lithia::dispose(&x);
        lithia::flush().await;
        // `PARTIAL` gives way once every parent fails, and one that is disposed of fails its children under `FAIL` only.
        let fails: bool = shows == disposed::FAIL;
        let held_back: State = if fails { State::Failed } else { State::Ready };
        assert_eq!((state_of(&partial), state_of(&none)), (held_back, State::Failed), "{shows:?}");
        n.set(2);
        lithia::flush().await;
        assert_eq!((*partial.get(), state_of(&partial)), (55, State::Ready), "{shows:?}");
        // Under `NONE` a parent gone for good fails it for good.
        let ends: (u32, State) = if fails { (101, State::Failed) } else { (55, State::Ready) };
        assert_eq!((*none.get(), state_of(&none)), ends, "{shows:?}");
    }
}

/// A child keeps the last item through a failure only while it may recover: with its last living parent gone, or under
/// `resilience: NONE`, the disposed node's value goes.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_child_that_never_recovers_lets_go_of_the_last_item() {
    let (n, dropped): (SourceHandle<u32>, Arc<AtomicBool>) = (node!(1), Arc::default());
    let failing: DerivedHandle<u32> = node!(|n| 100 / *n.get());
    let x: SourceHandle<Flags> = node!(Flags(Arc::default()));
    let partial: DerivedHandle<bool> =
        node!(|failing, x| *failing.get() == 0 && x.get().0.load(Ordering::SeqCst), { resilience: PARTIAL });
    lithia::flush().await;
    n.set(0);
    x.set(Flags(dropped.clone()));
    lithia::dispose(&x);
    lithia::flush().await;
    assert_eq!((state_of(&partial), dropped.load(Ordering::SeqCst)), (State::Failed, false), "it may recover");
    lithia::dispose(&failing);
    lithia::flush().await;
    assert_eq!((state_of(&partial), dropped.load(Ordering::SeqCst)), (State::Failed, true));

    let (n, dropped): (SourceHandle<u32>, Arc<AtomicBool>) = (node!(1), Arc::default());
    let failing: DerivedHandle<u32> = node!(|n| 100 / *n.get());
    let x: SourceHandle<Flags> = node!(Flags(Arc::default()));
    let none: DerivedHandle<bool> =
        node!(|failing, x| *failing.get() == 0 && x.get().0.load(Ordering::SeqCst), { resilience: NONE });
    lithia::flush().await;
    n.set(0);
    x.set(Flags(dropped.clone()));
    lithia::dispose(&x);
    lithia::flush().await;
    assert_eq!((state_of(&none), dropped.load(Ordering::SeqCst)), (State::Failed, true));
}

/// A held-back child nothing holds goes as the graph around it is let go of, and the last item with it.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_held_back_child_keeps_nothing_alive() {
    let before: usize = lithia::testing::live_nodes().await;
    let dropped: Arc<AtomicBool> = Arc::default();
    {
        let (n, x): (SourceHandle<u32>, SourceHandle<Flags>) = (node!(1), node!(Flags(Arc::default())));
        let failing: DerivedHandle<u32> = node!(|n| 100 / *n.get());
        let _ = node!(|failing, x| *failing.get() == 0 && x.get().0.load(Ordering::SeqCst), { resilience: PARTIAL });
        lithia::flush().await;
        n.set(0);
        x.set(Flags(dropped.clone()));
        lithia::dispose(&x);
        drop(x);
        lithia::flush().await;
        assert!(!dropped.load(Ordering::SeqCst), "the child may recover");
    }
    lithia::flush().await;
    assert_eq!((lithia::testing::live_nodes().await, dropped.load(Ordering::SeqCst)), (before, true));
}

/// The state a disposed output shows is no change that its readers wait for: nothing keeps them for it.
#[lithia::test]
async fn a_reader_of_a_disposed_outputs_state_is_not_kept_for_it() {
    for shows in EVERY_DISPOSED {
        let before: usize = lithia::testing::live_nodes().await;
        let go_on: Arc<Notify> = Arc::default();
        let (started, starts): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
        let (ended, ends): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
        {
            let (x, waits): (SourceHandle<u32>, Arc<Notify>) = (node!(1, { disposed: shows }), go_on.clone());
            let host = node!(async |x| (y: u32 { disposed: shows }, z: u32) {
                starts.fetch_add(1, Ordering::SeqCst);
                waits.notified().await;
                let _: lithia::Ref<u32> = x.get();
                emit { y: 0, z: 0 };
                ends.fetch_add(1, Ordering::SeqCst);
            });
            let state = host.y.state();
            let _ = node!(|state, host.z| {
                let _ = (state.try_get(), host.z.try_get());
            });
            go_on.notify_one();
            until(|| count(&ended) == 1).await;
            lithia::flush().await;
            lithia::dispose(&host.y);
            lithia::flush().await;
            x.set(2);
            lithia::dispose(&x);
            until(|| count(&started) == 2).await;
            lithia::flush().await;
            go_on.notify_one();
            until(|| count(&ended) == 2).await;
            lithia::testing::settled(&host.z).await;
        }
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, before, "{shows:?}");
    }
}

/// A keyed child whose creator could still refresh it is a constant once that lets go of it: its value's streams end.
#[lithia::test]
async fn a_keyed_child_ends_its_streams_as_its_creator_lets_go_of_it() {
    for shows in EVERY_DISPOSED {
        let (x, n): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1, { disposed: shows }), node!(1));
        let made: Made = Arc::default();
        let makes: Made = made.clone();
        let maker: DerivedHandle<()> = node!(|n| {
            let _: u32 = *n.get();
            let child: DerivedHandle<u32> = node!(|x| *x.get() * 10, { key: 1 });
            *makes.lock().unwrap() = Some(child);
        });
        lithia::flush().await;
        let child: DerivedHandle<u32> = made.lock().unwrap().take().expect("the body ran");
        let mut values: Changes<u32> = child.changes();
        assert_eq!(values.next().await.as_deref(), Some(&10));
        x.set(5);
        lithia::dispose(&x);
        assert_eq!(values.next().await.as_deref(), Some(&50));
        lithia::flush().await;
        lithia::dispose(&maker);
        lithia::flush().await;
        let ended: Result<_, _> = tokio::time::timeout(std::time::Duration::from_secs(5), values.next()).await;
        assert!(ended.expect("nothing changes it any more").is_none(), "{shows:?}");
        assert_eq!((*child.get(), state_of(&child)), (50, State::Ready), "{shows:?}");
    }
}

/// What the last run on a disposed node makes on that node belongs to its result: it runs on the last item too, a node
/// in a node made there, and a keyed one refreshed by it.
#[lithia::test]
async fn what_the_last_run_makes_runs_on_the_last_item_too() {
    for shows in EVERY_DISPOSED {
        let x: SourceHandle<u32> = node!(1, { disposed: shows });
        let made: Arc<Mutex<Vec<DerivedHandle<u32>>>> = Arc::default();
        let makes: Arc<Mutex<Vec<DerivedHandle<u32>>>> = made.clone();
        let outer: DerivedHandle<u32> = node!(|x| {
            let deeper: Arc<Mutex<Vec<DerivedHandle<u32>>>> = makes.clone();
            let inner: DerivedHandle<u32> = node!(|x| {
                let innermost: DerivedHandle<u32> = node!(|x| *x.get() * 100);
                deeper.lock().unwrap().push(innermost);
                *x.get() * 10
            });
            let keyed: DerivedHandle<u32> = node!(|x| *x.get() * 1000, { key: 0 });
            makes.lock().unwrap().extend([inner, keyed]);
            *x.get()
        });
        lithia::flush().await;
        made.lock().unwrap().clear();
        x.set(5);
        lithia::dispose(&x);
        lithia::flush().await;
        let mut shown: Vec<(u32, State)> =
            made.lock().unwrap().iter().map(|node: &DerivedHandle<u32>| (*node.get(), state_of(node))).collect();
        shown.sort_by_key(|(value, _): &(u32, State)| *value);
        assert_eq!(*outer.get(), 5, "{shows:?}");
        assert_eq!(shown, [(50, State::Ready), (500, State::Ready), (5000, State::Ready)], "{shows:?}");
    }
}

/// What the run before made is replaced by that last run, and doesn't run on the last item: that keeps it for nothing, though
/// a reader no one uses still keeps its memory.
#[lithia::test]
async fn what_the_last_run_replaces_does_not_run_on_the_last_item() {
    for shows in EVERY_DISPOSED {
        let x: SourceHandle<u32> = node!(1, { disposed: shows });
        let runs: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
        let readers: Arc<Mutex<Vec<lithia::StateReader>>> = Arc::default();
        let ran: Arc<Mutex<Vec<(u32, u32)>>> = runs.clone();
        let unused: Arc<Mutex<Vec<lithia::StateReader>>> = readers.clone();
        let outer: DerivedHandle<u32> = node!(|x| {
            let made_on: u32 = *x.get();
            let runs: Arc<Mutex<Vec<(u32, u32)>>> = ran.clone();
            let child: DerivedHandle<()> = node!(|x| runs.lock().unwrap().push((*made_on, *x.get())));
            unused.lock().unwrap().push(child.node.state());
            made_on
        });
        lithia::flush().await;
        x.set(5);
        lithia::dispose(&x);
        lithia::flush().await;
        assert_eq!((*outer.get(), readers.lock().unwrap().len()), (5, 2), "{shows:?}");
        assert_eq!(*runs.lock().unwrap(), [(1, 1), (5, 5)], "{shows:?}");
    }
}

/// What such a run refreshes counts as made by it: a keyed child that let go of the last item, with its creator held back,
/// runs on it again with the new captures.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_keyed_child_refreshed_by_the_last_run_runs_on_the_last_item_again() {
    for shows in EVERY_DISPOSED {
        let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1, { disposed: shows }));
        let failing: DerivedHandle<u32> = node!(|n| 100 / *n.get());
        let made: Made = Arc::default();
        let makes: Made = made.clone();
        let maker: DerivedHandle<u32> = node!(
            |failing, x| {
                let label: u32 = *failing.get();
                let child: DerivedHandle<u32> = node!(|x| *x.get() * 1000 + label, { key: 1 });
                *makes.lock().unwrap() = Some(child);
                *x.get() + label
            },
            { resilience: PARTIAL }
        );
        lithia::flush().await;
        n.set(0);
        lithia::flush().await;
        x.set(5);
        lithia::dispose(&x);
        lithia::flush().await;
        n.set(2);
        lithia::flush().await;
        let child: DerivedHandle<u32> = made.lock().unwrap().take().expect("the body ran");
        assert_eq!((*maker.get(), state_of(&maker)), (55, State::Ready), "{shows:?}");
        assert_eq!((*child.get(), state_of(&child)), (5050, State::Ready), "{shows:?}");
    }
}

/// A constant refreshes nothing: the keyed nodes it made are constants too, if they read nothing that can change.
#[lithia::test]
async fn a_keyed_child_of_a_constant_is_a_constant() {
    for shows in EVERY_DISPOSED {
        let (x, n): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1, { disposed: shows }), node!(1));
        let made: Made = Arc::default();
        let makes: Made = made.clone();
        let maker: DerivedHandle<u32> = node!(|x, n| {
            let child: DerivedHandle<u32> = node!(|x| *x.get() * 10, { key: 1 });
            *makes.lock().unwrap() = Some(child);
            *x.get() + *n.get()
        });
        lithia::flush().await;
        x.set(5);
        lithia::dispose(&x);
        lithia::flush().await;
        // At rest by now, the child asks no more by itself whether its maker can still refresh it.
        lithia::dispose(&n);
        lithia::flush().await;
        let child: DerivedHandle<u32> = made.lock().unwrap().take().expect("the body ran");
        let mut values: Changes<u32> = child.changes();
        let ended: Result<_, _> = tokio::time::timeout(std::time::Duration::from_secs(5), values.next()).await;
        assert!(ended.expect("nothing changes it any more").is_none(), "{shows:?}");
        assert_eq!((*maker.get(), *child.get(), state_of(&child)), (6, 50, State::Ready), "{shows:?}");
    }
}

/// A keyed child of a disposed node, whose creator is disposed of on another thread as its rerun compares the child's
/// captures; whether that disposal ended meanwhile, and the copies left of what the rerun captured.
async fn disposed_as_it_compares(shows: Disposed) -> (DerivedHandle<u32>, bool, Arc<()>) {
    let (n, x): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1, { disposed: shows }));
    let (act, made, ended): (Act, Made, Arc<AtomicBool>) = Default::default();
    let captured: Arc<Mutex<Arc<()>>> = Arc::default();
    let (acts, makes, captures): (Act, Made, Arc<Mutex<Arc<()>>>) = (act.clone(), made.clone(), captured.clone());
    let maker: DerivedHandle<()> = node!(|n| {
        let _counted: Arc<()> = captures.lock().unwrap().clone();
        let given: ActsAsCompared = ActsAsCompared { label: *n.get(), act: acts.clone(), _counted };
        let child: DerivedHandle<u32> = node!(|x| *x.get() * 10 + given.label, { key: 1 });
        *makes.lock().unwrap() = Some(child);
    });
    lithia::flush().await;
    lithia::dispose(&x);
    lithia::flush().await;
    let counted: Arc<()> = Arc::default();
    *captured.lock().unwrap() = counted.clone();
    let ends: Arc<AtomicBool> = ended.clone();
    *act.lock().unwrap() = Some(Box::new(move || {
        let (done, is_done): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            lithia::dispose(&maker);
            let _ = done.send(());
        });
        ends.store(is_done.recv_timeout(std::time::Duration::from_secs(5)).is_ok(), Ordering::SeqCst);
    }));
    n.set(2);
    lithia::flush().await;
    *captured.lock().unwrap() = Arc::default();
    let child: DerivedHandle<u32> = made.lock().unwrap().take().expect("the body ran");
    (child, ended.load(Ordering::SeqCst), counted)
}

/// A comparison of captures runs with no lock of lithia's held: what it waits for may dispose of the node's creator.
#[lithia::test]
async fn a_comparison_of_captures_may_wait_for_a_disposal() {
    for shows in EVERY_DISPOSED {
        let (_child, ended, _): (DerivedHandle<u32>, bool, Arc<()>) = disposed_as_it_compares(shows).await;
        assert!(ended, "{shows:?}: the disposal waited for the comparison");
    }
}

/// A refresh that meets a constant leaves nothing in it: neither the new body nor what that captured.
#[lithia::test]
async fn a_refresh_of_a_constant_installs_nothing() {
    for shows in EVERY_DISPOSED {
        let (child, _, counted): (DerivedHandle<u32>, bool, Arc<()>) = disposed_as_it_compares(shows).await;
        until(|| Arc::strong_count(&counted) == 1).await;
        assert_eq!((*child.get(), state_of(&child)), (11, State::Ready), "{shows:?}");
    }
}
