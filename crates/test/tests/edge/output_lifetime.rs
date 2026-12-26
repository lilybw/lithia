// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `reflow` and `dispose` of one output: it alone reruns its readers or becomes a ghost, and its host-node and the
//! other outputs go on (spec §3.7, §7.6, §10.4, §10.5).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, Metadata, Readable, SourceHandle, State, node};
use lithia_test::until;

use super::drops::Flags;

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

fn state_of(node: &impl Metadata) -> State {
    *node.state().get()
}

/// A counter, and the clone a body moves in.
fn counter() -> (Arc<AtomicU32>, Arc<AtomicU32>) {
    let runs: Arc<AtomicU32> = Arc::default();
    (runs.clone(), runs)
}

/// A reflow of an output reruns that output's readers alone: not its body, nor the readers of the others.
#[lithia::test]
async fn a_reflow_of_an_output_reruns_its_readers_alone() {
    let n: SourceHandle<u32> = node!(1);
    let (body_runs, in_body): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let host = node!(|n| (x: u32, y: u32) {
        in_body.fetch_add(1, Ordering::SeqCst);
        emit { x: *n.get(), y: *n.get() + 1 };
    });
    let (x_runs, in_x): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let (y_runs, in_y): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let reads_x: DerivedHandle<u32> = node!(|host.x| {
        in_x.fetch_add(1, Ordering::SeqCst);
        *host.x.get()
    });
    let reads_y: DerivedHandle<u32> = node!(|host.y| {
        in_y.fetch_add(1, Ordering::SeqCst);
        *host.y.get()
    });
    lithia::testing::settled(&reads_x).await;
    lithia::testing::settled(&reads_y).await;
    let before: (u32, u32, u32) = (count(&body_runs), count(&x_runs), count(&y_runs));
    lithia::reflow(&host.x);
    lithia::flush().await;
    lithia::testing::settled(&reads_x).await;
    lithia::testing::settled(&reads_y).await;
    assert_eq!((count(&body_runs), count(&x_runs), count(&y_runs)), (before.0, before.1 + 1, before.2));
}

/// A disposed output is a ghost while its host-node runs on: what the body emits there is dropped, what it emits
/// elsewhere lands, and a write to it panics or gives the error.
#[lithia::test]
async fn a_disposed_output_drops_what_its_body_emits_and_the_body_goes_on() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (x: u32 { disposed: MASK }, y: u32) {
        emit { x: *n.get() };
        emit { y: *n.get() };
    });
    let reads_y: DerivedHandle<u32> = node!(|host.y| *host.y.get());
    lithia::testing::settled(&reads_y).await;
    lithia::dispose(&host.x);
    assert_eq!(
        (state_of(&host.x), state_of(&host.y), *host.node.state().get()),
        (State::Ready, State::Ready, State::Ready),
        "`MASK` shows a ghost as it was"
    );
    n.set(2);
    lithia::testing::settled(&reads_y).await;
    assert_eq!((*host.x.get(), *host.y.get(), *reads_y.get()), (1, 2, 2), "the emit to the ghost landed");
    assert_eq!(lithia::try_reflow(&host.x), Err(lithia::DisposedError));
    assert_eq!(lithia::try_reflow(&host.y), Ok(()));

    let source = node!((a: u32, b: u32) {});
    lithia::dispose(&source.a);
    assert_eq!(source.a.try_set(3), Err(lithia::SetError(3)));
    source.b.set(3);
    assert_eq!(*source.b.get(), 3);
    let refused: Result<(), Box<dyn std::any::Any + Send>> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source.a.set(4)));
    assert!(refused.is_err(), "a write of a disposed output did not panic");
}

/// Disposing an output frees the nodes that depend on nothing else, those below them too; one that depends on
/// another output or node as well runs again and lives on.
#[lithia::test]
async fn disposing_an_output_frees_what_depends_on_it_alone() {
    let host = node!((x: u32, y: u32) {});
    let (runs, in_both): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let only_x: DerivedHandle<u32> = node!(|host.x| *host.x.get());
    let below: DerivedHandle<u32> = node!(|only_x| *only_x.get());
    let both: DerivedHandle<bool> = node!(|host.x, host.y, below| {
        in_both.fetch_add(1, Ordering::SeqCst);
        state_of(&host.x) == State::Ghost
    });
    let only_y: DerivedHandle<u32> = node!(|host.y| *host.y.get());
    lithia::testing::settled(&both).await;
    let before: u32 = count(&runs);
    lithia::dispose(&host.x);
    lithia::flush().await;
    lithia::testing::settled(&both).await;
    assert_eq!((state_of(&only_x), state_of(&below)), (State::Ghost, State::Ghost));
    assert_eq!((*both.get(), count(&runs)), (true, before + 1), "the survivor runs once, and sees the ghost");
    host.y.set(5);
    lithia::testing::settled(&only_y).await;
    assert_eq!((*only_y.get(), state_of(&only_y), state_of(&both)), (5, State::Ready, State::Ready));
}

/// What a disposed output awaited is dropped, its streams end, and its value drops, with the host-node alive.
#[lithia::test]
async fn a_disposed_output_lets_go_of_its_load_its_streams_and_its_value() {
    let (dropped, dropped_with_load): (Arc<AtomicBool>, Arc<AtomicBool>) = (Arc::default(), Arc::default());
    let host = node!((x { init: Flags(dropped.clone()) }, y: u32) {});
    let mut values: lithia::Changes<Flags> = host.x.changes();
    let mut states: lithia::Changes<State> = host.x.state().changes();
    let held: Flags = Flags(dropped_with_load.clone());
    host.x.load(async move {
        let _held: Flags = held;
        std::future::pending::<Flags>().await
    });
    lithia::dispose(&host.x);
    let ended: Result<Option<lithia::Ref<Flags>>, tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(5), values.next()).await;
    assert!(matches!(ended, Ok(None)), "the output's stream outlived its disposal");
    let mut seen: Vec<State> = Vec::new();
    while let Some(state) = states.next().await {
        seen.push(*state);
    }
    assert_eq!(seen.last(), Some(&State::Ghost), "{seen:?}");
    until(|| dropped.load(Ordering::SeqCst)).await;
    until(|| dropped_with_load.load(Ordering::SeqCst)).await;
    host.y.set(1);
    assert_eq!(*host.y.get(), 1);
}

/// A node made of a disposed output alone is a ghost from the start; one that depends on another output too lives.
#[lithia::test]
async fn a_node_made_of_a_disposed_output_alone_is_a_ghost() {
    let host = node!((x: u32, y: u32) {});
    lithia::dispose(&host.x);
    let alone: DerivedHandle<u32> = node!(|host.x| host.x.try_get().map_or(0, |x: lithia::Ref<u32>| *x));
    let both: DerivedHandle<u32> = node!(|host.x, host.y| *host.y.get() + 1);
    lithia::testing::settled(&both).await;
    assert_eq!((state_of(&alone), state_of(&both), *both.get()), (State::Ghost, State::Ready, 1));
}

/// A handle to a disposed output keeps its host-node, and disposing the host-node after it frees the rest.
#[lithia::test]
async fn a_host_node_is_disposed_after_one_of_its_outputs() {
    let host = node!((x: u32, y: u32) {});
    let reads_y: DerivedHandle<u32> = node!(|host.x, host.y| *host.y.get());
    lithia::testing::settled(&reads_y).await;
    lithia::dispose(&host.x);
    lithia::dispose(&host.x); // a ghost already: nothing more
    lithia::flush().await;
    lithia::testing::settled(&reads_y).await;
    assert_eq!(state_of(&reads_y), State::Ready);
    lithia::dispose(&host);
    assert_eq!((state_of(&host.y), state_of(&reads_y)), (State::Ghost, State::Ghost));
}

/// Support reaches a node through the outputs that are not disposed: an effect held by an output's edge alone stops
/// with it, and one that another output still reaches runs on.
#[lithia::test]
async fn an_effect_left_with_a_live_output_is_supported_through_it() {
    let host = node!((x: u32, y: u32) {});
    let seen: Arc<AtomicU32> = Arc::default();
    let sees: Arc<AtomicU32> = seen.clone();
    let _ = node!(|host.x, host.y| {
        sees.store(*host.y.get(), Ordering::SeqCst);
    });
    lithia::flush().await;
    lithia::dispose(&host.x);
    lithia::flush().await;
    host.y.set(9);
    until(|| seen.load(Ordering::SeqCst) == 9).await;
    drop(host);
    assert_eq!(lithia::testing::live_nodes().await, 0, "the disposed output's edge still supports the effect");
}
