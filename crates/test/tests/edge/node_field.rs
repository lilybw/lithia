// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Every handle's reserved sub-node `node`: the node, its site, identity and own value, all a sub-graph keeps of its
//! host-node; and its state and error, each read, depended on and streamed (spec §3.3, §3.4, §3.7, §7.6, §10.2).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{
    Accessor, Changes, DerivedHandle, DisposedError, ErrorReader, Failure, SetError, Site, SourceHandle, State,
    StateReader, SubGraphType, node,
};

/// The runs counted by `runs`.
fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

/// A sub-graph's name and node path, as its type's `SubGraphType` tells them.
fn named<G: SubGraphType>(_: &G) -> (&'static str, &'static str) {
    (G::NAME, G::PATH)
}

/// A node that fails while `n` is zero, and holds `100 / n` otherwise.
fn quotient(n: &SourceHandle<u32>) -> DerivedHandle<u32> {
    node!(|n| {
        assert!(*n.get() != 0, "divided by zero");
        100 / *n.get()
    })
}

#[lithia::test]
async fn a_handles_node_reads_and_writes_the_nodes_own_value() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let reader: Accessor<u32> = count.accessor();
    lithia::flush().await;
    assert_eq!((*count.node.get(), *doubled.node.get(), *reader.node.get()), (3, 6, 3));
    // A write through `node` is the handle's own write: the child reruns for it.
    count.node.set(5);
    lithia::flush().await;
    assert_eq!((*count.get(), *doubled.node.get(), *reader.node.get()), (5, 10, 5));
}

#[lithia::test]
async fn a_nodes_site_is_where_its_call_stands_and_an_outputs_has_its_own_name() {
    let line: u32 = line!() + 1;
    let count: SourceHandle<u32> = node!(3);
    let site: &'static Site = count.node.site();
    assert_eq!((site.file, site.line), (file!(), line));
    // Every handle of one node gives one site, a static of its call.
    assert!(std::ptr::eq(site, count.accessor().node.site()));
    let split = node!(|count| (low, high) {
        emit { low: *count.get() % 10, high: *count.get() / 10 };
    });
    // An output is a node of its host-node's: its own name and path, at the same call (spec §3.3).
    let (host, high): (&'static Site, &'static Site) = (split.node.site(), split.high.node.site());
    assert_eq!((high.file, high.line, high.module), (host.file, host.line, host.module));
    assert_eq!((high.name, high.path), (&*format!("{}High", host.name), &*format!("{}.high", host.path)));
    assert_eq!(split.low.node.site().path, format!("{}.low", host.path));
    assert!(std::ptr::eq(high, split.high.accessor().node.site()));
    assert!(std::ptr::eq(host, split.node.handle().node.site()) && !std::ptr::eq(host, site));
}

/// What fails an output alone, and what fails its reader for that, names the output (spec §3.3, §9.2).
#[lithia::test]
async fn an_outputs_failure_names_the_output() {
    let host = node!((page: u32, r#type { init: 0u32 }) {
        emit { page: async { panic!("no page") } };
    });
    let reader: DerivedHandle<u32> = node!(|host.page| *host.page.get(), { resilience: NONE });
    let mut errors: ErrorReader = reader.node.error();
    while errors.next().await.is_some_and(|error: lithia::Ref<Option<Arc<Failure>>>| error.is_none()) {}
    let failure: Arc<Failure> = (*host.page.node.error().get()).clone().expect("the load failed");
    assert_eq!((failure.site.name, failure.site.path), (host.page.node.site().name, host.page.node.site().path));
    assert!(failure.site.path.ends_with("@host.page"), "{}", failure.site.path);
    let cause: Arc<Failure> = (*reader.node.error().get()).clone().expect("its parent failed").causes[0].clone();
    assert_eq!(cause.site.path, failure.site.path);
    assert!(format!("{:?}", host.r#type).contains(&format!("{}", host.r#type.node.site())));
    assert!(host.r#type.node.site().path.ends_with("@host.type"));
}

#[lithia::test]
async fn a_sub_graphs_node_has_everything_about_its_host_node() {
    let n: SourceHandle<u32> = node!(2);
    let split = node!(|n| (low) {
        emit { low: *n.get() % 10 };
        *n.get() * 10
    });
    let source = node!((a: u32) {
        emit { a: 1 };
        5u32
    });
    let rect = node!(w: 2u32, h: 3u32);
    lithia::flush().await;
    // Its reads, as its handle's.
    assert_eq!((*split.node.try_get().expect("no ghost"), split.node.with(|v: &u32| *v + 1)), (20, 21));
    let mut values: Changes<u32> = split.node.changes();
    assert_eq!(values.next().await.as_deref(), Some(&20));
    // A source host-node's writes, `set`, `update` and `modify`, each with its `try_` form; its outputs keep theirs.
    source.node.update(|v: &u32| v + 1);
    source.node.modify(|v: &mut u32| *v *= 2);
    assert_eq!(*source.node.get(), 12);
    assert_eq!(source.node.try_update(|v: &u32| v - 2), Ok(()));
    assert_eq!(source.node.try_modify(|v: &mut u32| *v += 1), Ok(()));
    assert_eq!(source.node.try_set(*source.node.get() + 1), Ok(()));
    assert_eq!((*source.node.get(), *source.a.get()), (12, 1));
    // Its identity and its handle, which the sub-graph does not lend beside it.
    let host: &DerivedHandle<u32> = split.node.handle();
    assert_eq!(
        (split.node.id(), split.accessor().node.id(), split.setter().node.id()),
        (host.id(), host.id(), host.id())
    );
    assert_ne!(split.node.id(), split.low.id());
    // Its sub-graph's subtles, and where its call stands, its name and node path among it.
    assert_eq!((rect.node.subtle_names(), split.setter().node.subtle_names()), (&["w", "h"][..], &["low"][..]));
    assert_eq!((rect.node.site().name, rect.node.site().path), named(&rect));
    // A ghost's: `try_` forms hand the value or the error back.
    lithia::dispose(&source);
    assert_eq!(source.node.try_set(3), Err(SetError(3)));
    assert_eq!(source.node.try_update(|v: &u32| *v), Err(DisposedError));
}

#[lithia::test]
async fn a_node_scopes_in_place_and_a_plain_handle_keeps_its_own_methods_beside_its_nodes() {
    let n: SourceHandle<u32> = node!(1);
    let base: usize = lithia::testing::live_nodes().await;
    // A sub-graph's host-node scoped by its `node`: it lives by its handles alone, its sub-nodes with it.
    let split = node!(|n| (low) { emit { low: *n.get() } });
    split.node.scope();
    lithia::flush().await;
    assert_eq!(*split.low.get(), 1);
    drop(split);
    assert_eq!(lithia::testing::live_nodes().await, base);
    // A plain derived node's `node` scopes it as `scoped()` does, borrowing the handle.
    let doubled: DerivedHandle<u32> = node!(|n| *n.get() * 2);
    doubled.node.scope();
    drop(doubled);
    assert_eq!(lithia::testing::live_nodes().await, base);
    // A plain node's handle has its node's methods as its own too.
    let count: SourceHandle<u32> = node!(3);
    count.node.update(|v: &u32| v + 1);
    count.update(|v: &u32| v + 1);
    count.node.modify(|v: &mut u32| *v *= 2);
    assert_eq!((*count.get(), *count.node.get(), count.node.id()), (10, 10, count.id()));
    assert_eq!((count.node.try_set(11), count.try_set(12)), (Ok(()), Ok(())));
    assert_eq!(count.node.with(|v: &u32| *v), count.with(|v: &u32| *v));
    let reader: Accessor<u32> = count.accessor();
    assert_eq!((*reader.node.try_get().expect("no ghost"), reader.node.id()), (12, count.id()));
}

#[lithia::test]
async fn a_sub_graphs_node_is_its_host_node() {
    let count: SourceHandle<u32> = node!(4);
    let derived = node!(|count| (twice) {
        emit { twice: *count.get() * 2 };
        *count.get() + 1
    });
    let source = node!((a: u32) {
        emit { a: 1 };
        7u8
    });
    let rect = node!(w: 2u32, h: 3u32);
    lithia::flush().await;
    assert_eq!((*derived.node.get(), *derived.twice.get(), *source.node.get()), (5, 8, 7));
    assert_eq!(*rect.node.get(), ());
    // A source host-node's `node` writes its own value alone.
    source.node.set(9);
    assert_eq!((*source.node.get(), *source.a.get()), (9, 1));
    // The views read and write it as their host-node's handle does.
    assert_eq!(*source.accessor().node.get(), 9);
    source.setter().node.set(10);
    assert_eq!(*source.node.get(), 10);
    assert_eq!(rect.node.site().path, named(&rect).1);
}

#[lithia::test]
async fn a_reader_of_the_state_reruns_only_when_it_changes_and_one_of_the_error_only_when_that_does() {
    let n: SourceHandle<u32> = node!(1);
    // A plain derived node: it has its state and error stamps as a host-node has them.
    let cell: DerivedHandle<u32> = quotient(&n);
    let (states, errors, values): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let state: DerivedHandle<State> = node!(|cell.node.state() as state| {
        states.fetch_add(1, Ordering::SeqCst);
        *state.get()
    }, { init: State::Pending });
    let failed: DerivedHandle<bool> = node!(|cell.node.error()| {
        errors.fetch_add(1, Ordering::SeqCst);
        cell.node.error().get().is_some()
    });
    let _value: DerivedHandle<u32> = node!(|cell| {
        values.fetch_add(1, Ordering::SeqCst);
        *cell.get()
    });
    lithia::flush().await;
    let runs = || -> [u32; 3] { [&states, &errors, &values].map(|runs: &Arc<AtomicU32>| count(runs)) };
    assert_eq!(runs(), [1, 1, 1]);
    n.set(2); // the value changes, the state and the error do not
    lithia::flush().await;
    assert_eq!(runs(), [1, 1, 2]);
    n.set(0); // fails: the state and the error change, the value does not
    lithia::flush().await;
    assert_eq!((runs(), *state.get(), *failed.get()), ([2, 2, 2], State::Failed, true));
    n.set(0); // an equal write: nothing reruns
    n.set(0);
    lithia::flush().await;
    assert_eq!(runs(), [2, 2, 2]);
    // Fails anew from `Failed`: a synchronous rerun's `Pending` is never stabilized, so only the error changes.
    let first: Arc<Failure> = (*cell.node.error().get()).clone().expect("an error");
    n.set(0);
    lithia::flush().await;
    assert_eq!(runs(), [2, 2, 2], "an equal write does not rerun the cell");
    // A reflow reruns every reader of the value, an equal one too; of the state and the error, it reruns those whose
    // stamp moves.
    lithia::reflow(&cell);
    lithia::flush().await;
    assert_eq!(runs(), [2, 3, 3], "the error's reader reruns, the state's not: the state stays failed");
    assert!(!Arc::ptr_eq(&first, &(*cell.node.error().get()).clone().expect("an error")));
    n.set(4); // recovers: the state, the error and the value change
    lithia::flush().await;
    assert_eq!((runs(), *state.get(), *failed.get()), ([3, 4, 4], State::Ready, false));
}

/// A failed node whose rerun is still in its first poll shows its failure, though it releases its children meanwhile for
/// an input that did not change: the rerun's `Pending` passes, and the node is not `Ready` yet (spec §3.4, §7.6).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_failed_node_stays_failed_while_its_rerun_is_in_its_first_poll() {
    let n: SourceHandle<u32> = node!(0);
    let other: SourceHandle<u32> = node!(0);
    let tens: DerivedHandle<u32> = node!(|other| *other.get() / 10);
    let polled: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let (go_on, wait): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let wait: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(std::sync::Mutex::new(wait));
    let cell: DerivedHandle<u32> = node!(|n, tens| {
        assert!(*n.get() != 0, "failed on purpose");
        polled.notify_one();
        // Ends too once a failing test drops its sender.
        let _ = tokio::task::block_in_place(|| wait.lock().unwrap().recv());
        *n.get() + *tens.get()
    });
    let seen: Arc<std::sync::Mutex<Vec<(State, bool)>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|cell.node.state() as state, cell.node.error() as error| {
        seen.lock().unwrap().push((*state.get(), error.get().is_some()));
    });
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), [(State::Failed, true)]);
    n.set(1);
    polled.notified().await;
    // `tens` recomputes its value, so `cell` settles this window unchanged and releases its reader, mid-rerun.
    let (settles, settled): (tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>) =
        tokio::sync::oneshot::channel();
    other.set(5);
    lithia::defer(move || {
        let _ = settles.send(());
    });
    settled.await.expect("the window settles while the rerun goes on");
    let shown: (State, bool) = (*cell.node.state().get(), cell.node.error().get().is_some());
    go_on.send(()).unwrap();
    lithia::flush().await;
    lithia::testing::settled(&cell).await;
    assert_eq!(shown, (State::Failed, true));
    assert_eq!(*seen.lock().unwrap(), [(State::Failed, true), (State::Ready, false)]);
    assert_eq!(*cell.get(), 1);
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn the_error_is_kept_while_a_rerun_is_pending_and_cleared_by_its_success() {
    let n: SourceHandle<u32> = node!(0);
    let gate: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let cell: DerivedHandle<u32> = node!(async |n| {
        let input: u32 = *n.get();
        assert!(input != 1, "failed on purpose");
        if input == 2 {
            gate.notified().await;
        }
        input
    });
    let (states, errors): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let seen: DerivedHandle<(State, bool)> = node!(|cell.node.state() as state, cell.node.error() as error| {
        (*state.get(), error.get().is_some())
    }, { init: (State::Pending, false) });
    let _states: DerivedHandle<()> = node!(|cell.node.state()| {
        states.fetch_add(1, Ordering::SeqCst);
    });
    let _errors: DerivedHandle<()> = node!(|cell.node.error()| {
        errors.fetch_add(1, Ordering::SeqCst);
    });
    lithia::testing::settled(&cell).await;
    let base: [u32; 2] = [count(&states), count(&errors)];
    n.set(1);
    lithia::testing::settled(&cell).await;
    assert_eq!((*cell.node.state().get(), cell.node.error().get().is_some()), (State::Failed, true));
    assert_eq!([count(&states), count(&errors)], [base[0] + 1, base[1] + 1]);
    // The rerun suspends: `Pending`, its error still held, so the error's reader does not rerun.
    n.set(2);
    lithia_test::until(|| seen.get().0 == State::Pending).await;
    assert!(seen.get().1, "the rerun's reader of the error saw it cleared");
    let message: Option<String> =
        (*cell.node.error().get()).as_ref().map(|failure: &Arc<Failure>| failure.message.clone());
    assert_eq!(message.as_deref(), Some("failed on purpose"));
    assert_eq!([count(&states), count(&errors)], [base[0] + 2, base[1] + 1]);
    // Its success clears the error, with its state.
    gate.notify_one();
    lithia::testing::settled(&cell).await;
    lithia_test::until(|| *seen.get() == (State::Ready, false)).await;
    assert_eq!((*cell.get(), [count(&states), count(&errors)]), (2, [base[0] + 3, base[1] + 2]));
}

#[lithia::test]
async fn an_equal_item_and_a_write_are_successes_that_clear_the_error() {
    let n: SourceHandle<u32> = node!(5);
    // The same value either side of its failure: its next run's item is equal, and still clears the error.
    let clamped: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "zero");
        (*n.get()).min(1)
    });
    let children: Arc<AtomicU32> = Arc::default();
    let _child: DerivedHandle<u32> = node!(|clamped| {
        children.fetch_add(1, Ordering::SeqCst);
        *clamped.get()
    });
    lithia::flush().await;
    n.set(0);
    lithia::flush().await;
    assert!(clamped.node.error().get().is_some());
    n.set(7);
    lithia::flush().await;
    assert_eq!((*clamped.node.state().get(), clamped.node.error().get().is_none()), (State::Ready, true));
    assert_eq!(count(&children), 1, "the equal item reran no reader of the value");
    // An async source block that panics fails its node; a write is a success, which clears its error.
    let fed: SourceHandle<u32> = node!(async { panic!("the feed broke") }, { init: 3 });
    lithia::testing::settled(&fed).await;
    assert_eq!((*fed.node.state().get(), fed.node.error().get().is_some()), (State::Failed, true));
    fed.set(4);
    lithia::flush().await;
    assert_eq!((*fed.node.state().get(), fed.node.error().get().is_none()), (State::Ready, true));
}

#[lithia::test]
async fn a_writes_change_of_state_shows_once_delivered_and_its_value_at_once() {
    // Tolerated for now (spec §14): the state and the error read what was last stabilized, the value what
    // was written, so within the batch that writes it a failed source reads its new value and its old state.
    let fed: SourceHandle<u32> = node!(async { panic!("the feed broke") }, { init: 3 });
    lithia::testing::settled(&fed).await;
    fed.set(4);
    assert_eq!((*fed.node.get(), *fed.node.state().get(), fed.node.error().get().is_some()), (4, State::Failed, true));
    lithia::flush().await;
    assert_eq!((*fed.node.get(), *fed.node.state().get(), fed.node.error().get().is_some()), (4, State::Ready, false));
}

#[lithia::test]
async fn a_run_whose_item_changes_nothing_stabilizes_the_error_it_cleared() {
    let n: SourceHandle<u32> = node!(2);
    // Fails at one, and gives its value again at zero: an item that changes nothing, a success all the same.
    let cell: DerivedHandle<u32> = node!(|n| {
        let input: u32 = *n.get();
        assert!(input != 1, "one");
        input.max(2)
    });
    let failed: DerivedHandle<bool> = node!(|cell.node.error() as error| error.get().is_some());
    lithia::flush().await;
    n.set(1);
    lithia::flush().await;
    assert!(*failed.get());
    n.set(0);
    lithia::flush().await;
    assert!(cell.node.error().get().is_none());
    assert!(!*failed.get(), "the error's reader saw it cleared");
}

#[lithia::test]
async fn a_plain_nodes_state_is_a_parent_and_its_value_readers_never_rerun_for_it() {
    let (source, other): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let (sources, values): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    // A plain source is `Ready` until disposed: its writes rerun no reader of its state. A second parent can still rerun
    // the reader after the source's disposal.
    let source_state: DerivedHandle<State> = node!(|source.node.state(), other| {
        sources.fetch_add(1, Ordering::SeqCst);
        *source.node.state().get()
    }, { init: State::Pending });
    let cell: DerivedHandle<u32> = quotient(&source);
    let _values: DerivedHandle<u32> = node!(|cell| {
        values.fetch_add(1, Ordering::SeqCst);
        *cell.get()
    });
    lithia::flush().await;
    for value in [2, 0, 4] {
        source.set(value);
        lithia::flush().await;
    }
    // The cell failed and recovered, its value changing once: 100 to 50 to 50 (failed) to 25.
    assert_eq!((count(&sources), count(&values)), (1, 3));
    assert_eq!(*source_state.get(), State::Ready);
    // Its disposal is no change: the reader sees it a ghost at its next run.
    lithia::dispose(&source);
    lithia::flush().await;
    assert_eq!((count(&sources), *source_state.get()), (1, State::Ready));
    other.set(2);
    lithia::flush().await;
    assert_eq!((count(&sources), *source_state.get()), (2, State::Ghost));
}

#[lithia::test]
async fn readers_are_handles_a_body_captures_and_streams_of_what_they_read() {
    let n: SourceHandle<u32> = node!(1);
    let cell: DerivedHandle<u32> = quotient(&n);
    let state: StateReader = cell.node.state();
    let error: ErrorReader = cell.node.error();
    assert_eq!((state.id(), error.id()), (cell.id(), cell.id()));
    // A captured reader reads as a captured handle does; a reader is a dependency like any handle.
    let failed: DerivedHandle<bool> = node!(|state| *state.get() == State::Failed && error.get().is_some());
    let mut states: StateReader = cell.node.state();
    lithia::flush().await;
    assert_eq!(states.next().await.as_deref(), Some(&State::Ready));
    n.set(0);
    lithia::flush().await;
    assert!(*failed.get());
    assert_eq!(states.next().await.as_deref(), Some(&State::Failed));
    let mut errors: ErrorReader = cell.node.error();
    assert!(errors.next().await.is_some_and(|error: lithia::Ref<Option<Arc<Failure>>>| error.is_some()));
    n.set(5);
    lithia::flush().await;
    assert_eq!(states.next().await.as_deref(), Some(&State::Ready));
    assert!(errors.next().await.is_some_and(|error: lithia::Ref<Option<Arc<Failure>>>| error.is_none()));
    // A reader's `Debug` names its node and what it reads, as a handle's does.
    assert!(format!("{state:?}").starts_with("StateReader { id: ") && format!("{state:?}").contains("state: Ready"));
    assert!(format!("{error:?}").contains("error: None"));
    // Disposal ends the streams, after the ghost's state.
    lithia::dispose(&cell);
    assert_eq!(states.next().await.as_deref(), Some(&State::Ghost));
    assert!(states.next().await.is_none() && errors.next().await.is_none());
}

#[lithia::test]
async fn an_output_that_fails_with_its_host_node_shows_it_in_its_own_state() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (low, high { resilience: NONE }) {
        assert!(*n.get() != 0, "zero");
        emit { low: *n.get() % 10, high: *n.get() / 10 };
    });
    let states: Arc<AtomicU32> = Arc::default();
    let high_state: DerivedHandle<State> = node!(|split.high.node.state() as state| {
        states.fetch_add(1, Ordering::SeqCst);
        *state.get()
    }, { init: State::Pending });
    lithia::flush().await;
    assert_eq!((*split.node.state().get(), *split.low.node.state().get()), (State::Ready, State::Ready));
    n.set(0);
    lithia::flush().await;
    assert_eq!((*split.low.node.state().get(), *high_state.get(), count(&states)), (State::Ready, State::Failed, 2));
    assert!(split.high.node.error().get().is_some());
    n.set(12); // its outputs change and its state does: the state's reader reruns for the state alone
    lithia::flush().await;
    assert_eq!((*high_state.get(), count(&states)), (State::Ready, 3));
    n.set(13);
    lithia::flush().await;
    assert_eq!(count(&states), 3, "an output's change is no change of its state");
}
