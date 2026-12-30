// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A failure is a state: it ends no run and no load, and the next write clears the node's own, while one through its
//! parents stays for as long as they fail it (spec §3.4, §9.2).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::testing::settled;
use lithia::{DerivedHandle, Failure, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

async fn failing() -> u32 {
    if std::hint::black_box(true) { panic!("refused") } else { 1 }
}

fn shown(node: &DerivedHandle<u32>) -> State {
    *node.node.state().get()
}

fn message(node: &DerivedHandle<u32>) -> Option<String> {
    let error: Option<Arc<Failure>> = (*node.node.error().get()).clone();
    error.map(|failure: Arc<Failure>| failure.message.clone())
}

/// What a run that waits in its middle does once its parent failed: gives a value, or panics.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AfterItsWait {
    Returns,
    Panics,
}

/// A node over `x` whose runs wait at `gate`, and count those that began and those that got past it.
fn saving(
    x: &SourceHandle<u32>,
    gate: &Arc<Notify>,
    began: &Arc<AtomicU32>,
    saved: &Arc<AtomicU32>,
    then: AfterItsWait,
) -> DerivedHandle<u32> {
    let (gate, began, saved): (Arc<Notify>, Arc<AtomicU32>, Arc<AtomicU32>) =
        (gate.clone(), began.clone(), saved.clone());
    node!(async |x| {
        let value: u32 = *x.get();
        let nth: u32 = began.fetch_add(1, Ordering::SeqCst);
        gate.notified().await;
        saved.fetch_add(1, Ordering::SeqCst);
        assert!(nth > 0 || *then == AfterItsWait::Returns, "its own");
        value + 4
    }, { resilience: NONE })
}

/// A run that took over another's change goes on as the parents fail its node, which fails no more as soon as they
/// recover, nor does what fails with it, though the run that change asks for waits (spec §7.2, §9.2).
#[lithia::test]
async fn a_node_whose_run_is_not_superseded_fails_no_more_once_its_parents_recover() {
    let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
    let (began, saved): (Arc<AtomicU32>, Arc<AtomicU32>) = (Arc::default(), Arc::default());
    let page: DerivedHandle<u32> = saving(&x, &gate, &began, &saved, AfterItsWait::Returns);
    let below: DerivedHandle<u32> = node!(|page| *page.get() + 1, { resilience: NONE });
    until(|| began.load(Ordering::SeqCst) == 1).await;
    x.set(2);
    until(|| began.load(Ordering::SeqCst) == 2).await;
    x.load(failing());
    until(|| (shown(&page), shown(&below)) == (State::Failed, State::Failed)).await;
    x.set(3);
    until(|| (shown(&page), shown(&below)) == (State::Pending, State::Ready)).await;
    assert_eq!((message(&page), message(&below)), (None, None));
    assert_eq!((began.load(Ordering::SeqCst), saved.load(Ordering::SeqCst)), (2, 0), "that run goes on");
    gate.notify_one();
    until(|| began.load(Ordering::SeqCst) == 3).await;
    gate.notify_one();
    settled(&page).await;
    assert_eq!((shown(&page), *page.get(), saved.load(Ordering::SeqCst)), (State::Ready, 7, 2));
    until(|| *below.get() == 8).await;
}

/// A `lithia::reflow` of a node its parents fail waits for the run under way, as one of any other node does, whether they
/// recover before that ends or after (spec §7.2, §9.2).
#[lithia::test]
async fn a_reflow_of_a_failed_node_waits_for_the_run_under_way() {
    for recovers_first in [true, false] {
        let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
        let (began, saved): (Arc<AtomicU32>, Arc<AtomicU32>) = (Arc::default(), Arc::default());
        let page: DerivedHandle<u32> = saving(&x, &gate, &began, &saved, AfterItsWait::Returns);
        let runs = || -> (u32, u32) { (began.load(Ordering::SeqCst), saved.load(Ordering::SeqCst)) };
        until(|| runs() == (1, 0)).await;
        x.load(failing());
        until(|| shown(&page) == State::Failed).await;
        lithia::reflow(&page);
        lithia::flush().await;
        if recovers_first {
            x.set(1);
            until(|| shown(&page) == State::Pending).await;
            lithia::flush().await;
            assert_eq!(runs(), (1, 0), "the run under way goes on");
            gate.notify_one();
        } else {
            gate.notify_one();
            until(|| runs() == (1, 1)).await;
            lithia::flush().await;
            assert_eq!((runs(), shown(&page)), ((1, 1), State::Failed));
            x.set(1);
        }
        until(|| runs() == (2, 1)).await;
        gate.notify_one();
        settled(&page).await;
        assert_eq!((runs(), shown(&page), *page.get()), ((2, 2), State::Ready, 5), "recovers first: {recovers_first}");
    }
}

/// A node without a value yet shows no `Pending` between the failure of its parents and the value of a run that gives it
/// one at once (spec §7.6).
#[lithia::test]
async fn a_node_that_never_ran_goes_from_failed_to_ready_as_its_parents_recover() {
    let x: SourceHandle<u32> = node!(1);
    x.load(failing());
    until(|| *x.node.state().get() == State::Failed).await;
    let page: DerivedHandle<u32> = node!(|x| *x.get() + 1, { resilience: NONE });
    let state: lithia::StateReader = page.node.state();
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|state| states.lock().unwrap().push(*state.get()));
    until(|| states.lock().unwrap().last() == Some(&State::Failed)).await;
    states.lock().unwrap().clear();
    x.set(3);
    settled(&page).await;
    until(|| states.lock().unwrap().last() == Some(&State::Ready)).await;
    assert_eq!((*page.get(), &*states.lock().unwrap()), (4, &vec![State::Ready]));
}

/// Nor does a propagation window that settles within that run's first poll show one: only the poll's end says which.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_node_that_never_ran_stays_failed_while_its_first_run_is_in_its_first_poll() {
    let (x, other): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
    x.load(failing());
    until(|| *x.node.state().get() == State::Failed).await;
    let tens: DerivedHandle<u32> = node!(|other| *other.get() / 10);
    let polled: Arc<Notify> = Arc::default();
    let (go_on, wait): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let wait: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(wait));
    let page: DerivedHandle<u32> = node!(|x, tens| {
        polled.notify_one();
        // Ends too once a failing test drops its sender.
        let _ = tokio::task::block_in_place(|| wait.lock().unwrap().recv());
        *x.get() + *tens.get()
    }, { resilience: NONE });
    let state: lithia::StateReader = page.node.state();
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|state| states.lock().unwrap().push(*state.get()));
    until(|| states.lock().unwrap().last() == Some(&State::Failed)).await;
    lithia::flush().await;
    states.lock().unwrap().clear();
    x.set(3);
    polled.notified().await;
    // `tens` keeps its value, so `page` settles this window unchanged and releases its reader, mid-run.
    let (settles, window_settled): (tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>) =
        tokio::sync::oneshot::channel();
    other.set(5);
    lithia::defer(move || {
        let _ = settles.send(());
    });
    window_settled.await.expect("the window settles while the run goes on");
    let shown_meanwhile: State = shown(&page);
    go_on.send(()).unwrap();
    until(|| states.lock().unwrap().last() == Some(&State::Ready)).await;
    settled(&page).await;
    assert_eq!((shown_meanwhile, *page.get(), &*states.lock().unwrap()), (State::Failed, 3, &vec![State::Ready]));
}

/// A body whose parent fails as it runs goes on to its end; its value is there to read at once, by readers that run on
/// it, and counts once the parent recovers, unless that brings a new one.
#[lithia::test]
async fn a_body_goes_on_as_its_nodes_parent_fails_and_its_value_stands_once_that_recovers() {
    for recovers_to in [1, 2] {
        let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
        let (began, saved): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
        let sum: DerivedHandle<u32> = saving(&x, &gate, &began, &saved, AfterItsWait::Returns);
        let read: Arc<Mutex<Vec<u32>>> = Arc::default();
        let noted: Arc<Mutex<Vec<u32>>> = read.clone();
        let _reader = node!(|sum| noted.lock().unwrap().push(*sum.get()));
        until(|| began.load(Ordering::SeqCst) == 1).await;
        x.load(failing());
        until(|| shown(&sum) == State::Failed).await;
        gate.notify_one();
        until(|| read.lock().unwrap().last() == Some(&5)).await;
        settled(&sum).await;
        assert_eq!((shown(&sum), *sum.get(), message(&sum).as_deref()), (State::Failed, 5, Some("parent failed")));
        x.set(recovers_to);
        gate.notify_one();
        until(|| shown(&sum) == State::Ready).await;
        settled(&sum).await;
        assert_eq!((*sum.get(), message(&sum)), (recovers_to + 4, None));
        assert_eq!((began.load(Ordering::SeqCst), saved.load(Ordering::SeqCst)), (recovers_to, recovers_to));
        let expected: Vec<u32> = if recovers_to == 1 { vec![0, 5] } else { vec![0, 5, 6] };
        assert_eq!(*read.lock().unwrap(), expected);
    }
}

/// A parent that recovers as the body still runs leaves the run to give its value, and the node `Pending` for it; a new
/// value supersedes the run, as at any other time.
#[lithia::test]
async fn a_parent_that_recovers_as_the_body_runs_leaves_the_node_to_that_run_or_a_newer_one() {
    for recovers_to in [1, 2] {
        let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
        let (began, saved): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
        let sum: DerivedHandle<u32> = saving(&x, &gate, &began, &saved, AfterItsWait::Returns);
        until(|| began.load(Ordering::SeqCst) == 1).await;
        x.load(failing());
        until(|| shown(&sum) == State::Failed).await;
        x.set(recovers_to);
        until(|| shown(&sum) == State::Pending && began.load(Ordering::SeqCst) == recovers_to).await;
        gate.notify_one();
        until(|| shown(&sum) == State::Ready).await;
        settled(&sum).await;
        assert_eq!((*sum.get(), message(&sum)), (recovers_to + 4, None));
        assert_eq!((began.load(Ordering::SeqCst), saved.load(Ordering::SeqCst)), (recovers_to, 1));
    }
}

/// A body that panics after its node's parent failed has failed the node itself, so it runs again once the parent
/// recovers.
#[lithia::test]
async fn a_body_that_panics_after_its_nodes_parent_failed_runs_again_once_that_recovers() {
    let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
    let (began, saved): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let sum: DerivedHandle<u32> = saving(&x, &gate, &began, &saved, AfterItsWait::Panics);
    until(|| began.load(Ordering::SeqCst) == 1).await;
    x.load(failing());
    until(|| shown(&sum) == State::Failed).await;
    gate.notify_one();
    until(|| saved.load(Ordering::SeqCst) == 1).await;
    settled(&sum).await;
    assert_eq!((shown(&sum), message(&sum).as_deref()), (State::Failed, Some("parent failed")));
    gate.notify_one();
    x.set(1);
    until(|| shown(&sum) == State::Ready).await;
    settled(&sum).await;
    assert_eq!((*sum.get(), message(&sum), began.load(Ordering::SeqCst)), (5, None, 2));
}

/// The messages of the causes `error` names, in their order.
fn causes(error: &Option<Arc<Failure>>) -> Vec<String> {
    error
        .iter()
        .flat_map(|error: &Arc<Failure>| &error.causes)
        .map(|cause: &Arc<Failure>| cause.message.clone())
        .collect()
}

/// While its parents fail a node its error is theirs, and names what the node failed with itself after them, whichever
/// came first: the readers of its error see each change once.
#[lithia::test]
async fn an_error_through_the_parents_names_the_nodes_own_failure_too() {
    for parent_first in [true, false] {
        let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
        let page: DerivedHandle<u32> = node!(async |x| {
            let _: u32 = *x.get();
            gate.notified().await;
            assert!(std::hint::black_box(false), "of its own");
            1
        }, { init: 0, resilience: NONE });
        let error_of_page = page.node.error();
        let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let _reader: DerivedHandle<()> = node!(|error_of_page| {
            seen.lock().unwrap().push(causes(&error_of_page.get()));
        });
        let last_seen = || -> Vec<String> { seen.lock().unwrap().last().cloned().unwrap_or_default() };
        // The node's run has read its parent and waits.
        lithia::flush().await;
        if parent_first {
            x.load(failing());
            until(|| last_seen() == ["refused"]).await;
            gate.notify_one();
        } else {
            gate.notify_one();
            until(|| message(&page).as_deref() == Some("of its own")).await;
            x.load(failing());
        }
        until(|| last_seen() == ["refused", "of its own"]).await;
        settled(&page).await;
        assert_eq!((shown(&page), message(&page).as_deref()), (State::Failed, Some("parent failed")));
        // Once the parent recovers the node runs again, as it had failed by itself.
        gate.notify_one();
        x.set(1);
        until(|| message(&page).as_deref() == Some("of its own")).await;
        settled(&page).await;
        let of_the_parent: Vec<Vec<String>> =
            seen.lock().unwrap().iter().filter(|causes: &&Vec<String>| !causes.is_empty()).cloned().collect();
        let both: Vec<String> = vec!["refused".to_owned(), "of its own".to_owned()];
        assert_eq!(of_the_parent, if parent_first { vec![vec!["refused".to_owned()], both] } else { vec![both] });
    }
}

/// What failed the host-node before the code of its output's load emits.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FailedBy {
    ItsParent,
    ItsOwnPanic,
}

/// The code of a load emits to its node and beside it whatever failed the node meanwhile: the node's own failure ends with
/// that value, and one through its parent with the parent's.
#[lithia::test]
async fn the_code_of_a_load_emits_on_after_its_node_failed() {
    for (failed_by, hands_over) in [
        (FailedBy::ItsParent, false),
        (FailedBy::ItsParent, true),
        (FailedBy::ItsOwnPanic, false),
        (FailedBy::ItsOwnPanic, true),
    ] {
        let (x, gate): (SourceHandle<u32>, Arc<Notify>) = (node!(1), Arc::default());
        let runs: Arc<AtomicU32> = Arc::default();
        let host = node!(|x| (a: u32, b: u32) {
            let (value, gate, hands_over): (u32, Arc<Notify>, bool) = (*x.get(), gate.clone(), *hands_over);
            runs.fetch_add(1, Ordering::SeqCst);
            emit { a: async move {
                gate.notified().await;
                if hands_over {
                    emit { b: async move { value + 1 }, node: async move { value + 2 } };
                } else {
                    emit { b: value + 1, node: value + 2 };
                }
                value + 3
            } };
            assert!(*failed_by == FailedBy::ItsParent, "its own");
        }, { resilience: NONE });
        until(|| runs.load(Ordering::SeqCst) == 1).await;
        if failed_by == FailedBy::ItsParent {
            x.load(failing());
        }
        let shows = |state: State| *host.node.state().get() == state;
        until(|| shows(State::Failed)).await;
        gate.notify_one();
        until(|| (*host.node.get(), *host.a.get(), *host.b.get()) == (3, 4, 2)).await;
        settled(&host).await;
        let case: String = format!("{failed_by:?}, hands over {hands_over}");
        assert_eq!((shown(&host.a), shown(&host.b)), (State::Ready, State::Ready), "{case}");
        assert!(shows(if failed_by == FailedBy::ItsParent { State::Failed } else { State::Ready }), "{case}");
        x.set(1);
        until(|| shows(State::Ready)).await;
        settled(&host).await;
        assert!(host.node.error().get().is_none(), "{case}");
        assert_eq!((*host.node.get(), runs.load(Ordering::SeqCst)), (3, 1), "{case}");
    }
}

/// A load for the node's own value that fails fails the node until the body's next emit.
#[lithia::test]
async fn an_emit_clears_the_failure_of_the_load_before_it() {
    let gate: Arc<Notify> = Arc::default();
    let node: SourceHandle<u32> = node!({
        emit { node: failing() };
        gate.notified().await;
        emit { node: 5 };
    });
    until(|| *node.node.state().get() == State::Failed).await;
    gate.notify_one();
    until(|| *node.node.state().get() == State::Ready).await;
    assert_eq!((*node.get(), node.node.error().get().is_none()), (5, true));
}
