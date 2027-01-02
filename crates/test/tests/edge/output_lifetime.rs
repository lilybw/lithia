// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `reflow`, `dispose` and `scope` of one output: it alone reruns its readers, becomes a ghost or lets go of what
//! depends on it, and its host-node and the other outputs go on (spec §3.7, §7.6, §10.2, §10.4, §10.5).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, Metadata, Readable, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::{Semaphore, oneshot};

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

/// A reflow of a host-node is its own value's: its body reruns, and an output's readers rerun only for what it emits
/// there anew (spec §7.6, Reflow).
#[lithia::test]
async fn a_reflow_of_a_host_node_reruns_no_reader_of_an_output_that_stays_as_it_was() {
    let source = node!((x) { emit { x: 1u32 } });
    let input: SourceHandle<u32> = node!(1);
    let derived = node!(|input| (x: u32) { emit { x: *input.get() }; *input.get() });
    let (own_runs, in_own): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let (output_runs, in_output): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let (source_runs, in_source): (Arc<AtomicU32>, Arc<AtomicU32>) = (own_runs.clone(), in_own.clone());
    let (part_runs, in_part): (Arc<AtomicU32>, Arc<AtomicU32>) = (output_runs.clone(), in_output.clone());
    let _own: DerivedHandle<u32> = node!(|derived| {
        in_own.fetch_add(1, Ordering::SeqCst);
        *derived.node.get()
    });
    let _output: DerivedHandle<u32> = node!(|derived.x| {
        in_output.fetch_add(1, Ordering::SeqCst);
        *derived.x.get()
    });
    lithia::flush().await;
    let before: (u32, u32) = (count(&own_runs), count(&output_runs));
    lithia::reflow(&derived);
    lithia::flush().await;
    assert_eq!((count(&own_runs), count(&output_runs)), (before.0 + 1, before.1));

    let _own: DerivedHandle<()> = node!(|source| {
        let _: () = *source.node.get();
        in_source.fetch_add(1, Ordering::SeqCst);
    });
    let _part: DerivedHandle<u32> = node!(|source.x| {
        in_part.fetch_add(1, Ordering::SeqCst);
        *source.x.get()
    });
    lithia::flush().await;
    let before: (u32, u32) = (count(&source_runs), count(&part_runs));
    lithia::reflow(&source);
    lithia::flush().await;
    assert_eq!((count(&source_runs), count(&part_runs)), (before.0 + 1, before.1));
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

/// Disposing an output reruns none of its readers and disposes of none: one that depends on nothing else is a constant, and
/// those below it too; one that depends on another output or node as well sees the ghost at its next run.
#[lithia::test]
async fn disposing_an_output_leaves_what_depends_on_it_alone() {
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
    assert_eq!((state_of(&only_x), state_of(&below)), (State::Ready, State::Ready));
    assert_eq!((*both.get(), count(&runs)), (false, before), "a reader ran for the disposal");
    assert_eq!(lithia::try_reflow(&below), Ok(()));
    host.y.set(5);
    lithia::testing::settled(&only_y).await;
    lithia::testing::settled(&both).await;
    assert_eq!((*both.get(), count(&runs)), (true, before + 1), "the next run sees the ghost, and is the only one");
    assert_eq!((*only_y.get(), state_of(&only_y), state_of(&both)), (5, State::Ready, State::Ready));
}

/// A reader of a disposed output's state reruns for no later run of its host-node: the disposal is no change to run on.
#[lithia::test]
async fn a_reader_of_a_disposed_outputs_state_hears_no_more_of_its_host_node() {
    // Two parents, or the write would go unframed.
    let (n, step, other): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0), node!(0));
    let host = node!(|n, step| (x: u32, y: u32) {
        emit { x: *n.get(), y: *n.get() + *step.get() };
    });
    let (runs, in_reader): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let reader: DerivedHandle<u32> = node!(|host.x.node.state() as _state, other| {
        in_reader.fetch_add(1, Ordering::SeqCst);
        *other.get()
    });
    let reads_y: DerivedHandle<u32> = node!(|host.y| *host.y.get());
    lithia::testing::settled(&reader).await;
    lithia::testing::settled(&reads_y).await;
    let before: u32 = count(&runs);
    lithia::dispose(&host.x);
    lithia::flush().await;
    n.set(2);
    lithia::flush().await;
    lithia::testing::settled(&reader).await;
    assert_eq!((*reads_y.get(), count(&runs)), (2, before));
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

/// A node made of a disposed output alone runs once, as one that depends on another output too does.
#[lithia::test]
async fn a_node_made_of_a_disposed_output_alone_runs_once() {
    let host = node!((x: u32, y: u32) {});
    lithia::dispose(&host.x);
    let alone: DerivedHandle<u32> = node!(|host.x| host.x.try_get().map_or(7, |x: lithia::Ref<u32>| *x));
    let both: DerivedHandle<u32> = node!(|host.x, host.y| *host.y.get() + 1);
    lithia::testing::settled(&both).await;
    lithia::testing::settled(&alone).await;
    assert_eq!((*alone.get(), state_of(&alone), state_of(&both), *both.get()), (7, State::Ready, State::Ready, 1));
}

/// A handle to a disposed output keeps its host-node, and disposing the host-node after it leaves the rest.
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
    host.y.set(3);
    lithia::testing::settled(&reads_y).await;
    assert_eq!((state_of(&host.y), state_of(&reads_y), *reads_y.get()), (State::Ready, State::Ready, 3));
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

/// What depends on a scoped output stops once nobody holds that output, whatever else it depends on; the host-node and
/// the readers of its other outputs go on.
#[lithia::test]
async fn what_depends_on_a_scoped_output_stops_with_its_handles() {
    let base: usize = lithia::testing::live_nodes().await;
    let clock: SourceHandle<u32> = node!(0);
    let host = node!((x: u32, y: u32) {});
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = (host.x.clone(), host.y.clone());
    drop(host);
    x.node.scope();
    let (of_x, in_x): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let (of_y, in_y): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let _ = node!(|x, y, clock| in_x.store(*x.get() + *y.get() + *clock.get(), Ordering::SeqCst));
    let _ = node!(|y| in_y.store(*y.get(), Ordering::SeqCst));
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    let another: SourceHandle<u32> = x.clone();
    drop(x);
    clock.set(1);
    until(|| count(&of_x) == 1).await;
    drop(another);
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "the effect outlived the scoped output's handles");
    clock.set(2);
    y.set(5);
    until(|| count(&of_y) == 5).await;
    assert_eq!(count(&of_x), 1);
    drop((clock, y));
    assert_eq!(lithia::testing::live_nodes().await, base, "the last output's handle held the host-node");
}

/// A scoped output that lost its last handle has ended, and a handle a body hands out later brings back neither it nor what
/// read it (spec §10.1, §10.4).
#[lithia::test]
async fn a_scoped_output_stays_over_for_a_handle_taken_on_it_later() {
    let give: SourceHandle<bool> = node!(false);
    let host = node!((x: u32, y: u32) {});
    let (x, _y): (SourceHandle<u32>, SourceHandle<u32>) = (host.x.clone().scoped(), host.y.clone());
    drop(host);
    let (runs, counts): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    node!(|x| {
        let _ = x.get();
        counts.fetch_add(1, Ordering::SeqCst);
    });
    let slot: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
    let _gives: DerivedHandle<()> = node!(|give| {
        if *give.get() {
            *slot.lock().unwrap() = Some(x.clone());
        }
    });
    lithia::flush().await;
    drop(x);
    give.set(true);
    lithia::flush().await;
    let taken: SourceHandle<u32> = slot.lock().unwrap().take().expect("handed out by the body");
    taken.set(3);
    lithia::flush().await;
    assert_eq!((count(&runs), *taken.get()), (1, 0), "a write to it does nothing");
    assert!(taken.try_set(4).is_err());
}

/// A scoped output is held through what reads it while its own handle is in a `move` block, and by that handle from the
/// block's end on.
#[lithia::test]
async fn a_handle_moved_out_of_a_finished_move_block_holds_a_scoped_output() {
    let base: usize = lithia::testing::live_nodes().await;
    let host = node!((x: u32, y: u32) {});
    let (x, _y): (SourceHandle<u32>, SourceHandle<u32>) = (host.x.clone().scoped(), host.y.clone());
    drop(host);
    let held_reader: DerivedHandle<u32> = node!(|x| *x.get());
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(x);
    });
    let back: SourceHandle<u32> = rx.await.unwrap();
    lithia::testing::settled(&block).await;
    drop(held_reader);
    let (seen, sees): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let _ = node!(|back| sees.store(*back.get(), Ordering::SeqCst));
    lithia::flush().await;
    drop(back.clone()); // the effect falls if the output's count crosses zero; `back` keeps it above
    back.set(5);
    until(|| count(&seen) == 5).await;
    drop((block, back));
    assert_eq!(lithia::testing::live_nodes().await, base + 1);
}

/// A scoped output that has ended is disposed of by a body that captured it, as its reader is still at work: what it held
/// back, another output supports.
#[lithia::test]
async fn disposing_a_scoped_output_nobody_holds_lets_the_other_support_its_reader() {
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<u32> = node!(1);
    let host = node!((x: u32, y: u32) {});
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = (host.x.clone().scoped(), host.y.clone());
    drop(host);
    let (gate, stage): (Arc<Semaphore>, Arc<Semaphore>) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    let (passes, enters, disposed): (Arc<Semaphore>, Arc<Semaphore>, Arc<Semaphore>) =
        (gate.clone(), stage.clone(), stage.clone());
    let (seen, sees): (Arc<AtomicU32>, Arc<AtomicU32>) = counter();
    let d: DerivedHandle<()> = node!(async |x, y| {
        enters.add_permits(1);
        passes.acquire().await.unwrap().forget();
        sees.store(*y.get(), Ordering::SeqCst);
    });
    let w: DerivedHandle<()> = node!(|a| {
        if *a.get() > 1 {
            lithia::dispose(x);
            disposed.add_permits(1);
        }
    });
    stage.acquire().await.unwrap().forget();
    drop((x, d));
    a.set(2);
    stage.acquire().await.unwrap().forget();
    gate.add_permits(2);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 4, "the ghost still holds the reader back");
    y.set(9);
    until(|| count(&seen) == 9).await;
    drop(w);
}
