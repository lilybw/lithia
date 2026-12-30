// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a host-node's failure does to its outputs: nothing, unless their `resilience` says so (spec §3.7 rule 5, §9.2).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use lithia::testing::settled;
use lithia::{DerivedHandle, Failure, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

/// What the output shows now.
fn shown(output: &DerivedHandle<u32>) -> State {
    *output.node.state().get()
}

/// The message of what failed the output.
fn message(output: &DerivedHandle<u32>) -> Option<String> {
    let failure: Option<Arc<Failure>> = (*output.node.error().get()).clone();
    failure.map(|failure: Arc<Failure>| failure.message.clone())
}

/// `value` once `gate` lets it through.
async fn once(gate: Arc<Notify>, value: u32) -> u32 {
    gate.notified().await;
    value
}

/// Each output fails with its host-node or stays as it is by its own option, and `PARTIAL` is `NONE`: one host-node.
#[lithia::test]
async fn each_output_withstands_its_host_nodes_panic_as_its_own_resilience_says() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (
        by_default: u32,
        complete: u32 { resilience: COMPLETE },
        partial: u32 { resilience: PARTIAL },
        none: u32 { resilience: NONE }
    ) {
        let n: u32 = *n.get();
        emit { by_default: n, complete: n, partial: n, none: n };
        assert!(n != 2, "refused");
    });
    let shown_by_all = || [&host.by_default, &host.complete, &host.partial, &host.none].map(shown);
    settled(&host).await;
    assert_eq!(shown_by_all(), [State::Ready; 4]);
    n.set(2);
    settled(&host).await;
    assert_eq!(*host.node.state().get(), State::Failed);
    assert_eq!(shown_by_all(), [State::Ready, State::Ready, State::Failed, State::Failed]);
    assert_eq!((*host.by_default.get(), *host.none.get()), (2, 2), "what the run emitted is there either way");
    assert_eq!((message(&host.complete), message(&host.none)), (None, Some("refused".to_owned())));
    n.set(3);
    settled(&host).await;
    assert_eq!(shown_by_all(), [State::Ready; 4]);
    assert_eq!(message(&host.none), None);
}

/// The options after the last comma are the host-node's alone: under `NONE` it fails, through its parent and by its own
/// panic, and its outputs, each a node with a `resilience` of its own, stay as they are.
#[lithia::test]
async fn the_host_nodes_own_resilience_is_none_of_its_outputs() {
    let x: SourceHandle<u32> = node!(1);
    let host = node!(|x| (a: u32, b: u32 { no_equals }) {
        let x: u32 = *x.get();
        emit { a: x, b: x };
        assert!(x != 2, "refused");
    }, { resilience: NONE });
    let shown_by_all = || (*host.node.state().get(), shown(&host.a), shown(&host.b));
    settled(&host).await;
    x.set(2);
    until(|| *host.node.state().get() == State::Failed).await;
    settled(&host).await;
    assert_eq!((shown_by_all(), *host.a.get()), ((State::Failed, State::Ready, State::Ready), 2), "its own panic");
    x.set(3);
    until(|| *host.node.state().get() == State::Ready).await;
    x.load(async { if std::hint::black_box(true) { panic!("of the parent") } else { 1 } });
    until(|| *host.node.state().get() == State::Failed).await;
    settled(&host).await;
    assert_eq!((shown_by_all(), *host.b.get()), ((State::Failed, State::Ready, State::Ready), 3), "its parent's");
    assert_eq!((message(&host.a), message(&host.b)), (None, None));
}

/// An output that fails with its host-node names what it failed with itself as well, until a write of it.
#[lithia::test]
async fn an_error_from_the_host_node_names_the_outputs_own_failure_until_a_write() {
    let host = node!((out: u32 { resilience: NONE }) {
        emit { out: 1 };
        1u32
    });
    let out: SourceHandle<u32> = host.out.clone();
    host.node.load(async { if std::hint::black_box(true) { panic!("refused") } else { 1 } });
    until(|| *out.node.state().get() == State::Failed).await;
    let shown_by_out = || -> (State, String, Vec<String>) {
        let error: Arc<Failure> = (*out.node.error().get()).clone().expect("failed");
        let causes: Vec<String> = error.causes.iter().map(|cause: &Arc<Failure>| cause.message.clone()).collect();
        (*out.node.state().get(), error.message.clone(), causes)
    };
    let refused: String = "refused".to_owned();
    assert_eq!(shown_by_out(), (State::Failed, refused.clone(), vec![]));
    out.load(async { if std::hint::black_box(true) { panic!("of its own") } else { 1 } });
    until(|| shown_by_out().2 == ["of its own"]).await;
    assert_eq!(shown_by_out(), (State::Failed, refused.clone(), vec!["of its own".to_owned()]));
    out.set(5);
    settled(&host).await;
    assert_eq!((shown_by_out(), *out.get()), ((State::Failed, refused, vec![]), 5));
}

/// A child under `NONE` of an output under `NONE` fails with the host-node, and comes back once a run of that ends well.
#[lithia::test]
async fn a_strict_child_of_an_output_fails_and_recovers_with_the_outputs_host_node() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (out: u32 { resilience: NONE }) {
        let n: u32 = *n.get();
        assert!(n != 2, "refused");
        if n == 1 {
            emit { out: 7 };
        }
    });
    let out: DerivedHandle<u32> = host.out.clone();
    let strict: DerivedHandle<u32> = node!(|out| *out.get() + 1, { resilience: NONE });
    settled(&strict).await;
    assert_eq!((shown(&strict), *strict.get()), (State::Ready, 8));
    n.set(2);
    until(|| shown(&strict) == State::Failed).await;
    assert_eq!(shown(&out), State::Failed);
    n.set(3);
    until(|| shown(&strict) == State::Ready).await;
    settled(&strict).await;
    assert_eq!((shown(&out), *out.get(), *strict.get()), (State::Ready, 7, 8), "nothing emitted it again");
}

/// A write of the host-node's own value ends its failure, and so that of the outputs that failed with it.
#[lithia::test]
async fn a_write_of_the_own_value_brings_back_the_outputs_that_failed_with_the_host_node() {
    let host = node!((out: u32 { resilience: NONE }) {
        emit { out: 7 };
        1u32
    });
    let out: SourceHandle<u32> = host.out.clone();
    let strict: DerivedHandle<u32> = node!(|out| *out.get() + 1, { resilience: NONE });
    settled(&strict).await;
    host.node.load(async { 100 / std::hint::black_box(0u32) });
    until(|| shown(&strict) == State::Failed).await;
    host.node.set(1);
    until(|| shown(&strict) == State::Ready).await;
    settled(&strict).await;
    assert_eq!((*out.node.state().get(), *out.get(), *strict.get()), (State::Ready, 7, 8));
}

/// The host-node's own load fails it as a panic does, and the next one that lands ends that for the outputs too.
#[lithia::test]
async fn an_output_follows_what_becomes_of_its_host_nodes_own_load() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (out: u32 { resilience: NONE }, lasting: u32) {
        let n: u32 = *n.get();
        if n == 1 {
            emit { out: 7, lasting: 8 };
        }
        emit { node: async move {
            tokio::task::yield_now().await;
            assert!(n != 2, "refused");
            n
        } }
    });
    let out: DerivedHandle<u32> = host.out.clone();
    let strict: DerivedHandle<u32> = node!(|out| *out.get() + 1, { resilience: NONE });
    until(|| *host.node.get() == 1 && *strict.get() == 8).await;
    n.set(2);
    until(|| shown(&strict) == State::Failed).await;
    assert_eq!(
        (*host.node.state().get(), shown(&out), shown(&host.lasting)),
        (State::Failed, State::Failed, State::Ready)
    );
    n.set(3);
    until(|| *host.node.get() == 3 && shown(&strict) == State::Ready).await;
    settled(&strict).await;
    assert_eq!((shown(&out), *out.get()), (State::Ready, 7));
}

/// An output nothing has given a value fails with its host-node, and waits for its first value again once that recovers.
#[lithia::test]
async fn an_output_without_a_value_is_pending_again_once_its_host_node_recovers() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (strict: u32 { resilience: NONE }, lasting: u32) {
        let n: u32 = *n.get();
        assert!(n != 1, "refused");
        if n == 3 {
            emit { strict: n, lasting: n };
        }
    });
    let shown_by_both = || (shown(&host.strict), shown(&host.lasting));
    settled(&host).await;
    assert_eq!(shown_by_both(), (State::Failed, State::Pending));
    n.set(2);
    settled(&host).await;
    assert_eq!((*host.node.state().get(), shown_by_both()), (State::Ready, (State::Pending, State::Pending)));
    n.set(3);
    settled(&host).await;
    assert_eq!(shown_by_both(), (State::Ready, State::Ready));
}

/// What a run handed over before it panicked still comes, also to an output that fails with the host-node, which shows it
/// once that has failed no more.
#[lithia::test]
async fn a_load_handed_over_before_a_panic_lands_in_every_output() {
    let n: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let host = node!(|n| (lasting: u32, strict: u32 { resilience: NONE }) {
        let n: u32 = *n.get();
        if n == 1 {
            emit { lasting: once(gate.clone(), 5), strict: once(gate.clone(), 6) };
            panic!("refused");
        }
    });
    lithia::flush().await; // the loads wait at the gate since their first poll
    until(|| *host.node.state().get() == State::Failed).await;
    assert_eq!((shown(&host.lasting), shown(&host.strict)), (State::Pending, State::Failed));
    gate.notify_waiters();
    until(|| (*host.lasting.get(), *host.strict.get()) == (5, 6)).await;
    settled(&host).await;
    assert_eq!(
        (*host.node.state().get(), shown(&host.lasting), shown(&host.strict)),
        (State::Failed, State::Ready, State::Failed)
    );
    n.set(2);
    settled(&host).await;
    assert_eq!((*host.node.state().get(), shown(&host.strict)), (State::Ready, State::Ready));
}

/// Sets the flag as it is dropped.
struct EndsWith(Arc<AtomicBool>);

impl Drop for EndsWith {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A write to an output that fails with its host-node, by the body or from outside, is there to read at once and ends no
/// failure of the host-node's: the output shows it `Ready` once that recovers.
#[lithia::test]
async fn a_write_to_an_output_ends_no_failure_of_its_host_node_whoever_makes_it() {
    for emitted in [true, false] {
        let gate: Arc<Notify> = Arc::default();
        let of_the_body: Arc<Notify> = gate.clone();
        let host = node!((out: u32 { resilience: NONE }) async move {
            let gate: Arc<Notify> = of_the_body;
            emit { out: 1, node: async { 100 / std::hint::black_box(0u32) } };
            gate.notified().await;
            if emitted {
                emit { out: 2 };
            }
            gate.notified().await;
            emit { node: 7 };
        });
        let shown_by_both = || -> (State, State) { (*host.node.state().get(), *host.out.node.state().get()) };
        until(|| shown_by_both() == (State::Failed, State::Failed)).await;
        gate.notify_one();
        if !emitted {
            host.out.set(2);
        }
        until(|| *host.out.get() == 2).await;
        lithia::flush().await;
        assert_eq!(shown_by_both(), (State::Failed, State::Failed), "emitted: {emitted}");
        until(|| {
            gate.notify_one();
            shown_by_both() == (State::Ready, State::Ready)
        })
        .await;
        assert_eq!((*host.out.get(), (*host.out.node.error().get()).is_none()), (2, true), "emitted: {emitted}");
    }
}

/// A load brought from outside is none of the body's: the host-node's failure leaves it alone, and it lands beneath that.
#[lithia::test]
async fn a_load_from_outside_goes_on_as_the_host_node_fails() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let host = node!((out: u32 { resilience: NONE }) {
        emit { out: 1 };
        1u32
    });
    settled(&host).await;
    host.out.load(once(gate.clone(), 9));
    host.node.load(async { 100 / std::hint::black_box(0u32) });
    until(|| *host.out.node.state().get() == State::Failed).await;
    gate.notify_one();
    until(|| *host.out.get() == 9).await;
    assert_eq!((*host.node.state().get(), *host.out.node.state().get()), (State::Failed, State::Failed));
    host.node.set(1);
    until(|| *host.out.node.state().get() == State::Ready).await;
    assert_eq!(*host.out.get(), 9);
}

/// Nor does a later run drop it that gives the node nothing (spec §9.2).
#[lithia::test]
async fn a_load_from_outside_goes_on_through_a_run_that_gives_its_node_nothing() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(1);
    let let_through: Arc<Notify> = gate.clone();
    let maker = node!(|n| {
        let run: u32 = *n.get();
        // Without parents, it runs again only as its maker makes it again.
        let host = node!(
            (out: u32) {
                if run == 1 {
                    emit { out: 1 };
                }
                run
            },
            { key: 0u8 },
        );
        if run == 1 {
            host.out.load(once(let_through.clone(), 9));
        }
        Some(host.accessor())
    });
    let shown_as = || -> (u32, u32, State) {
        let held = maker.get();
        (*held)
            .as_ref()
            .map_or((0, 0, State::Pending), |host| (*host.node.get(), *host.out.get(), *host.out.node.state().get()))
    };
    until(|| shown_as() == (1, 1, State::Pending)).await;
    n.set(2);
    until(|| shown_as().0 == 2).await;
    lithia::flush().await;
    assert_eq!(shown_as(), (2, 1, State::Pending));
    gate.notify_one();
    until(|| shown_as() == (2, 9, State::Ready)).await;
}

/// A run's load in the place of one brought from outside gives way to the next run's at once: only one in the place of an
/// earlier run's holds the next back until it has ended (spec §9.2).
#[lithia::test]
async fn a_run_s_load_over_one_from_outside_gives_way_to_the_next_run_s() {
    let n: SourceHandle<u32> = node!(1);
    let maker = node!(|n| {
        let run: u32 = *n.get();
        let host = node!(
            (out: u32) {
                match run {
                    1 => { emit { out: 1 }; }
                    2 => { emit { out: async { std::future::pending::<u32>().await } }; }
                    _ => { emit { out: async { 9u32 } }; }
                }
                run
            },
            { key: 0u8 },
        );
        if run == 1 {
            host.out.load(std::future::pending::<u32>());
        }
        Some(host.accessor())
    });
    let shown_as = || -> (u32, u32, State) {
        let held = maker.get();
        (*held)
            .as_ref()
            .map_or((0, 0, State::Pending), |host| (*host.node.get(), *host.out.get(), *host.out.node.state().get()))
    };
    until(|| shown_as() == (1, 1, State::Pending)).await;
    n.set(2);
    until(|| shown_as() == (2, 1, State::Pending)).await;
    n.set(3);
    until(|| shown_as() == (3, 9, State::Ready)).await;
}

/// A write that changes nothing drops what an output awaited and shows it settled, and no reader of its value reruns.
#[lithia::test]
async fn an_equal_write_of_an_output_drops_its_load_and_reruns_no_reader() {
    let host = node!((out: u32) { emit { out: 4 } });
    let out: SourceHandle<u32> = host.out.clone();
    let (value_runs, state_runs): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let of_the_value: DerivedHandle<u32> = node!(|out| {
        value_runs.fetch_add(1, Ordering::SeqCst);
        *out.get()
    });
    let state_of_out = out.node.state();
    let of_the_state: DerivedHandle<State> = node!(|state_of_out| {
        state_runs.fetch_add(1, Ordering::SeqCst);
        *state_of_out.get()
    }, { init: State::Pending });
    settled(&of_the_value).await;
    settled(&of_the_state).await;
    let dropped: Arc<AtomicBool> = Arc::default();
    let ends: EndsWith = EndsWith(dropped.clone());
    out.load(async move {
        let _ends: EndsWith = ends;
        std::future::pending::<u32>().await
    });
    until(|| *of_the_state.get() == State::Pending).await;
    out.set(4);
    until(|| *of_the_state.get() == State::Ready && dropped.load(Ordering::SeqCst)).await;
    let state_ran: u32 = count(&state_runs);
    out.set(4);
    lithia::flush().await;
    assert_eq!((count(&value_runs), count(&state_runs)), (1, state_ran), "nothing changed");
}

/// A runtime's shutdown ends the body, which is the host-node's alone, and the loads, each its own output's.
#[test]
fn a_runtime_that_shuts_down_fails_the_host_node_and_what_it_leaves_without_a_value() {
    let runtime: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let host = runtime.block_on(async {
        let n: SourceHandle<u32> = node!(1);
        let host = node!(async |n| (kept: u32, strict: u32 { resilience: NONE }, awaited: u32, unwritten: u32) {
            emit { kept: *n.get(), strict: 5, awaited: async { std::future::pending::<u32>().await } };
            tokio::time::sleep(Duration::from_secs(60)).await;
            emit { unwritten: 1 };
        });
        until(|| shown(&host.strict) == State::Ready && shown(&host.kept) == State::Ready).await;
        host
    });
    drop(runtime);
    assert_eq!(*host.node.state().get(), State::Failed);
    assert_eq!((shown(&host.kept), *host.kept.get()), (State::Ready, 1));
    assert_eq!((shown(&host.strict), shown(&host.awaited)), (State::Failed, State::Failed));
    let shut_down: Option<String> = Some("runtime shut down".to_owned());
    assert_eq!((message(&host.strict), message(&host.awaited)), (shut_down.clone(), shut_down));
    assert_eq!((shown(&host.unwritten), message(&host.unwritten)), (State::Pending, None));
}
