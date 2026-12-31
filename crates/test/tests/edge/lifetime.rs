// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Reference counting, disposal and ghosts (spec §10).

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use lithia::{Changes, DerivedHandle, SourceHandle, State, StateReader, node};

/// A value that counts its drops; every two compare equal.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl PartialEq for Counted {
    fn eq(&self, _: &Counted) -> bool {
        true
    }
}

#[lithia::test]
async fn changes_end_when_the_node_is_freed() {
    let n: SourceHandle<u32> = node!(1);
    let mut stream: Changes<u32> = n.changes();
    assert_eq!(*stream.next().await.unwrap(), 1);
    drop(n);
    assert!(stream.next().await.is_none());
}

#[lithia::test]
async fn changes_on_a_ghost_end_at_once() {
    let n: SourceHandle<u32> = node!(1, { disposed: MASK });
    lithia::dispose(&n);
    let mut stream: Changes<u32> = n.changes();
    assert!(stream.next().await.is_none());
    assert_eq!(*n.get(), 1);
}

#[lithia::test]
async fn children_of_a_masked_ghost_keep_working() {
    let frozen: SourceHandle<i32> = node!(5, { disposed: MASK });
    let k: SourceHandle<i32> = node!(1);
    let child: DerivedHandle<i32> = node!(|frozen, k| *frozen.get() + *k.get());
    lithia::flush().await;
    lithia::dispose(&frozen);
    lithia::flush().await;
    assert!(child.node.state().get() == State::Ready);
    k.set(10);
    lithia::flush().await;
    assert_eq!(*child.get(), 15);
    // A new child behaves as the older one does.
    let late: DerivedHandle<i32> = node!(|frozen, k| *frozen.get() * *k.get());
    lithia::flush().await;
    assert_eq!(*late.get(), 50);
    k.set(2);
    lithia::flush().await;
    assert_eq!((*child.get(), *late.get()), (7, 10));
    // With only the ghost for a parent, it runs once, and is a constant.
    let constant: DerivedHandle<i32> = node!(|frozen| *frozen.get());
    lithia::flush().await;
    assert_eq!((*constant.node.state().get(), *constant.get()), (State::Ready, 5));
}

#[lithia::test]
async fn a_failing_ghost_fails_non_resilient_children() {
    let doomed: SourceHandle<i32> = node!(1);
    let k: SourceHandle<i32> = node!(1);
    let strict: DerivedHandle<i32> = node!(|doomed, k| *k.get(), { resilience: NONE });
    let lenient: DerivedHandle<i32> = node!(|doomed, k| *k.get());
    lithia::flush().await;
    lithia::dispose(&doomed);
    lithia::flush().await;
    assert_eq!(strict.node.state().get(), State::Failed);
    match &*strict.node.error().get() {
        Some(failure) => {
            assert_eq!(failure.message, "parent failed");
            assert_eq!(failure.causes.len(), 1);
            assert_eq!(failure.causes[0].message, "parent disposed");
        }
        None => panic!("a failed node holds its failure"),
    }
    assert!(lenient.node.state().get() == State::Ready, "the body never reads the ghost");
    // New children behave as the surviving ones do.
    let late_strict: DerivedHandle<i32> = node!(|doomed, k| *k.get(), { resilience: NONE });
    let late_lenient: DerivedHandle<i32> = node!(|doomed, k| *k.get());
    let late_reader: DerivedHandle<i32> = node!(|doomed, k| *doomed.get() + *k.get());
    lithia::flush().await;
    assert_eq!(late_strict.node.state().get(), State::Failed);
    match &*late_strict.node.error().get() {
        Some(failure) => assert_eq!(failure.causes[0].message, "parent disposed"),
        None => panic!("a failed node holds its failure"),
    }
    assert!(late_lenient.node.state().get() == State::Ready);
    assert!(late_reader.node.state().get() == State::Failed, "reading the ghost panics");
}

#[lithia::test]
async fn live_nodes_counts_disposals_and_drops() {
    let base: usize = lithia::testing::live_nodes().await;
    let root: SourceHandle<u32> = node!(1);
    let a: DerivedHandle<u32> = node!(|root| *root.get());
    let b: DerivedHandle<u32> = node!(|a| *a.get());
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    lithia::dispose(&root);
    lithia::dispose(&root);
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    assert!(b.node.state().get() == State::Ready);
    drop((a, b));
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn a_node_created_in_a_body_is_freed_when_the_value_lets_go() {
    let n: SourceHandle<u32> = node!(1);
    let base: usize = lithia::testing::live_nodes().await;
    let holder: DerivedHandle<Option<SourceHandle<u32>>> = node!(|n| {
        let inner: SourceHandle<u32> = node!(*n.get());
        if *n.get() == 1 { Some(inner) } else { None }
    });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "the holder and the node its value keeps");
    n.set(2);
    lithia::flush().await;
    // The replaced value is dropped, and its node with it; the source the second run
    // discarded stays in that run's generation until the holder's next run is decided.
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "the holder and its current generation");
    lithia::dispose(&holder);
    assert_eq!(lithia::testing::live_nodes().await, base, "disposal releases the generation");
}

#[lithia::test]
async fn effects_held_in_a_value_stop_with_it() {
    let rows: SourceHandle<Vec<SourceHandle<String>>> = node!(Vec::new());
    let printed: SourceHandle<u32> = node!(0);
    let _printers: DerivedHandle<Vec<DerivedHandle<()>>> = node!(|rows| {
        rows.get()
            .iter()
            .map(|row: &SourceHandle<String>| {
                let row: SourceHandle<String> = row.clone();
                node!(|row| {
                    let _ = row.get();
                    printed.update(|n: &u32| n + 1);
                })
            })
            .collect::<Vec<DerivedHandle<()>>>()
    });
    let first: SourceHandle<String> = node!("a".to_string());
    rows.set(vec![first.clone()]);
    lithia::flush().await;
    assert_eq!(*printed.get(), 1);
    rows.set(Vec::new()); // the old effects are dropped with the old value
    lithia::flush().await;
    let _ = lithia::testing::live_nodes().await; // waits for the replaced value's drop
    first.set("b".to_string());
    lithia::flush().await;
    assert_eq!(*printed.get(), 1, "the dropped effect no longer reacts");
}

#[lithia::test]
async fn a_returned_node_keeps_its_parents_alive() {
    fn make() -> DerivedHandle<Arc<str>> {
        let name: SourceHandle<String> = node!("lithia".to_string());
        node!(|name| Arc::from(name.get().as_str()))
    }
    let made: DerivedHandle<Arc<str>> = make();
    lithia::flush().await;
    assert_eq!(&**made.get(), "lithia");
}

#[lithia::test]
async fn a_creator_decides_its_children_before_they_run() {
    let input: SourceHandle<u32> = node!(0);
    let seen: Arc<std::sync::Mutex<Vec<(u32, u32)>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
    let _creator: DerivedHandle<()> = node!(|input| {
        let made_at: u32 = *input.get();
        // Rebuilt on every run: the old child must not see the input that replaces it.
        node!(|input| seen.lock().unwrap().push((*made_at, *input.get())));
    });
    lithia::flush().await;
    for value in 1..=3u32 {
        input.set(value);
        lithia::flush().await;
    }
    lithia::testing::settled(&input).await;
    let runs: Vec<(u32, u32)> = seen.lock().unwrap().clone();
    assert!(runs.iter().all(|(made_at, value): &(u32, u32)| made_at == value), "{runs:?}");
}

#[lithia::test]
async fn a_keyed_child_never_runs_with_the_captures_its_creator_replaces() {
    let input: SourceHandle<u32> = node!(0);
    let seen: Arc<std::sync::Mutex<Vec<(u32, u32)>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
    let _creator: DerivedHandle<()> = node!(|input| {
        let label: u32 = *input.get();
        node!(|input| seen.lock().unwrap().push((*label, *input.get())), { key: 0u8 });
    });
    lithia::flush().await;
    for value in 1..=3u32 {
        input.set(value);
        lithia::flush().await;
    }
    lithia::testing::settled(&input).await;
    let runs: Vec<(u32, u32)> = seen.lock().unwrap().clone();
    assert!(runs.iter().all(|(label, value): &(u32, u32)| label == value), "{runs:?}");
}

#[lithia::test]
async fn replaced_values_from_one_step_all_drop_once() {
    // More nodes than one gathered parcel holds, all replaced in the same propagation.
    const NODES: usize = 150;
    let dropped: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let tick: SourceHandle<u64> = node!(0);
    let nodes: Vec<DerivedHandle<Counted>> = (0..NODES)
        .map(|_| {
            let counter: Arc<AtomicUsize> = dropped.clone();
            node!(
                |tick| {
                    let _ = tick.get();
                    Counted(counter.clone())
                },
                { init: Counted(Arc::new(AtomicUsize::new(0))), no_equals },
            )
        })
        .collect();
    lithia::flush().await;
    for round in 1..=3 {
        tick.set(round);
        lithia::flush().await;
    }
    let _ = lithia::testing::live_nodes().await; // waits for queued drops
    assert_eq!(dropped.load(Ordering::SeqCst), 3 * NODES, "each replaced value dropped once");
    drop(nodes);
    drop(tick); // support held the nodes through their parent until now
    let _ = lithia::testing::live_nodes().await;
    assert_eq!(dropped.load(Ordering::SeqCst), 4 * NODES, "the last values go with their nodes");
}

#[lithia::test]
async fn values_equals_discards_drop_once() {
    let dropped: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let kept: SourceHandle<Counted> = node!(Counted(dropped.clone()), { equals: lithia::eq });
    for _ in 0..100 {
        kept.set(Counted(dropped.clone())); // equal: discarded, and dropped here once the write's lock is gone
    }
    let plain: SourceHandle<u64> = node!(5, { equals: lithia::eq });
    for _ in 0..100 {
        plain.set(5); // no drop glue: dropped at once
    }
    let _ = lithia::testing::live_nodes().await;
    assert_eq!(dropped.load(Ordering::SeqCst), 100);
    assert_eq!(*plain.get(), 5);
    drop(kept);
    let _ = lithia::testing::live_nodes().await;
    assert_eq!(dropped.load(Ordering::SeqCst), 101);
}

#[lithia::test]
async fn a_stream_started_late_or_across_disposal_sees_the_right_values() {
    let n: SourceHandle<u32> = node!(1);
    for value in 2..=5 {
        n.set(value); // no stream yet: nothing to notify
    }
    let mut early: Changes<u32> = n.changes();
    assert_eq!(*early.next().await.unwrap(), 5, "a first stream starts at the current value");
    n.set(6);
    assert_eq!(*early.next().await.unwrap(), 6);
    let mut second: Changes<u32> = n.changes();
    assert_eq!(*second.next().await.unwrap(), 6);
    lithia::dispose(&n);
    assert!(early.next().await.is_none(), "disposal ends a stream started before it");
    assert!(second.next().await.is_none());
    assert!(n.changes().next().await.is_none(), "a stream started after it ends at once");
}

#[lithia::test]
async fn disposal_ends_a_run_parked_on_a_future_that_never_wakes_it() {
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<u32> = node!(1);
    let waiting: DerivedHandle<u32> = node!(async |a| {
        let value: u32 = *a.get();
        std::future::pending::<()>().await;
        value
    });
    lithia::flush().await;
    lithia::dispose(&waiting);
    drop((a, waiting));
    lithia::flush().await;
    let left: Result<(), tokio::time::error::Elapsed> = tokio::time::timeout(Duration::from_secs(2), async {
        while lithia::testing::live_nodes().await > base {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(left.is_ok(), "the parked run kept its parent alive");
}

#[lithia::test]
async fn a_ghost_reports_the_state_its_disposed_option_names() {
    let failing: SourceHandle<u32> = node!(1);
    let masked: SourceHandle<u32> = node!(2, { disposed: MASK });
    let pending: SourceHandle<u32> = node!(3, { disposed: PEND });
    for node in [&failing, &masked, &pending] {
        lithia::dispose(node);
    }
    assert!(failing.node.state().get() == State::Ghost);
    assert!(masked.node.state().get() == State::Ready);
    assert!(pending.node.state().get() == State::Pending);
    assert_eq!((masked.try_set(4), pending.try_set(5)), (Err(lithia::SetError(4)), Err(lithia::SetError(5))));
    assert_eq!((*masked.get(), *pending.get()), (2, 3));
}

/// Records the thread it drops on.
struct DropsWhere(Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>);

impl Drop for DropsWhere {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(std::thread::current().id());
    }
}

/// Replaced, discarded and freed values drop on the thread that let them go, once it holds no lithia
/// lock: here, the only worker (spec §10.3).
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_replaced_value_drops_on_the_thread_that_let_it_go() {
    let threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
    let n: SourceHandle<DropsWhere> = node!(DropsWhere(threads.clone()));
    n.set(DropsWhere(threads.clone()));
    let same: SourceHandle<DropsWhere> =
        node!(DropsWhere(threads.clone()), { equals: |_: &DropsWhere, _: &DropsWhere| true });
    same.set(DropsWhere(threads.clone())); // equal: the new value is discarded
    let input: SourceHandle<u32> = node!(0);
    let made: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>> = threads.clone();
    let derived: DerivedHandle<DropsWhere> = node!(
        |input| {
            let _ = input.get();
            DropsWhere(made.clone())
        },
        { init: DropsWhere(threads.clone()) },
    );
    lithia::flush().await;
    input.set(1); // the run's item replaces the first one, on this thread: the only worker
    lithia::flush().await;
    let _ = lithia::testing::live_nodes().await;
    let here: std::thread::ThreadId = std::thread::current().id();
    let dropped: Vec<std::thread::ThreadId> = threads.lock().unwrap().clone();
    assert_eq!(dropped.len(), 4, "the written-over and the discarded value, the init value and the first item");
    assert!(dropped.iter().all(|thread: &std::thread::ThreadId| *thread == here), "{dropped:?}");
    drop((n, same, derived));
}

/// A gate a `Drop` waits on until the test opens it.
type Gate = Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;

/// A value whose drop blocks until its gate opens.
struct Blocks(Gate);

impl Drop for Blocks {
    fn drop(&mut self) {
        let (open, opened): &(std::sync::Mutex<bool>, std::sync::Condvar) = &self.0;
        let mut now: std::sync::MutexGuard<'_, bool> = open.lock().unwrap();
        while !*now {
            now = opened.wait(now).unwrap();
        }
    }
}

/// A `Drop` that blocks blocks the thread that let its value go, and no other: a value another thread
/// lets go of meanwhile drops there at once (spec §10.3).
#[lithia::test]
async fn a_drop_that_blocks_holds_up_no_drop_on_another_thread() {
    let gate: Gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let blocked: SourceHandle<Blocks> = node!(Blocks(gate.clone()));
    let drops: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let later: SourceHandle<Counted> = node!(Counted(drops.clone()));
    let started: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let entered: Arc<AtomicUsize> = started.clone();
    // Its value's drop blocks that thread until the gate opens.
    let blocking: std::thread::JoinHandle<()> = std::thread::spawn(move || {
        entered.store(1, Ordering::SeqCst);
        drop(blocked);
    });
    lithia_test::until(|| started.load(Ordering::SeqCst) == 1).await;
    drop(later);
    let dropped: bool = drops.load(Ordering::SeqCst) == 1;
    let (open, opened): &(std::sync::Mutex<bool>, std::sync::Condvar) = &gate;
    *open.lock().unwrap() = true;
    opened.notify_all();
    blocking.join().unwrap();
    assert!(dropped, "the later value dropped while the first drop was blocked");
}

/// A value whose drop writes 7 to the node it holds.
struct WritesOnDrop(SourceHandle<u32>);

impl Drop for WritesOnDrop {
    fn drop(&mut self) {
        self.0.set(7);
    }
}

impl PartialEq for WritesOnDrop {
    fn eq(&self, _: &WritesOnDrop) -> bool {
        true
    }
}

/// A value let go of inside an `update` closure drops once the closure's write lock is released, so
/// its `Drop` may write the node being updated (spec §10.3).
#[lithia::test]
async fn a_drop_inside_an_update_closure_runs_once_its_write_lock_is_released() {
    let x: SourceHandle<u32> = node!(0);
    let mut holder: Option<SourceHandle<WritesOnDrop>> = Some(node!(WritesOnDrop(x.clone())));
    x.update(move |v: &u32| {
        drop(holder.take()); // the last handle: its value's drop writes `x`
        *v + 1
    });
    lithia::flush().await;
    assert_eq!(*x.get(), 7);
}

/// A reader of a node's state that has been polled counts as a handle of the node, as any kept handle does, and lets it
/// go when it drops (spec §10.1).
#[lithia::test]
async fn a_state_reader_that_was_polled_holds_its_node_until_it_drops() {
    use futures_core::Stream;
    let base: usize = lithia::testing::live_nodes().await;
    let src: SourceHandle<u32> = node!(0);
    let effect: DerivedHandle<()> = node!(|src| {
        let _ = src.get();
    });
    lithia::flush().await;
    let mut state: lithia::StateReader = effect.node.state();
    let first = std::future::poll_fn(|cx: &mut std::task::Context<'_>| {
        std::task::Poll::Ready(std::pin::Pin::new(&mut state).poll_next(cx))
    })
    .await;
    assert!(first.is_ready());
    // Nothing else can change `src`, so only the reader keeps the effect.
    drop((src, effect));
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "the reader holds the node it reads");
    drop(state);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// An output takes a `disposed` option of its own; its host-node's is for the host-node's own value alone (spec §10.5).
#[lithia::test]
async fn an_output_takes_the_disposed_option() {
    let host = node!((masked { init: 1u32, disposed: MASK }, pending { init: 2u32, disposed: PEND }, plain { init: 3u32 }) {
        4u32
    }, { disposed: MASK });
    lithia::dispose(&host);
    assert_eq!(host.masked.try_get().as_deref(), Ok(&1));
    assert_eq!(host.plain.try_get().as_deref(), Ok(&3), "the host-node's disposal is none of its outputs'");
    assert_eq!(host.node.try_get().as_deref(), Ok(&4));
    lithia::dispose(&host.masked);
    lithia::dispose(&host.pending);
    lithia::dispose(&host.plain);
    assert_eq!(host.masked.try_get().as_deref(), Ok(&1));
    assert_eq!(host.pending.try_get().as_deref(), Ok(&2));
    assert!(host.plain.try_get().is_err(), "an output without the option is read as one with `disposed: FAIL`");
    let shown: [State; 3] =
        [&host.masked, &host.pending, &host.plain].map(|output: &SourceHandle<u32>| *output.node.state().get());
    assert_eq!(shown, [State::Ready, State::Pending, State::Ghost]);
}

/// A waker that hands each wake to the test and holds up the thread that woke it until the test lets it go on.
struct HoldsUpItsWakingThread {
    woken: std::sync::Mutex<std::sync::mpsc::Sender<()>>,
    go_on: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl std::task::Wake for HoldsUpItsWakingThread {
    fn wake(self: Arc<Self>) {
        // Either fails once the test has what it waited for.
        let _ = self.woken.lock().unwrap().send(());
        let _ = self.go_on.lock().unwrap().recv();
    }
}

/// A waker that holds up each thread that wakes it, one `()` sent to it for each, with what says that one is held.
fn holds_up_its_waking_thread() -> (std::task::Waker, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (woken, wakes) = std::sync::mpsc::channel::<()>();
    let (go_on, goes_on) = std::sync::mpsc::channel::<()>();
    let waker: std::task::Waker = std::task::Waker::from(Arc::new(HoldsUpItsWakingThread {
        woken: std::sync::Mutex::new(woken),
        go_on: std::sync::Mutex::new(goes_on),
    }));
    (waker, wakes, go_on)
}

/// Delivers `effect`'s creation and waits until the thread that ends its run is held up, before it lets go of the node;
/// it goes on once the sender drops. The effect's stream of its state, which holds it weakly, is what that thread wakes.
async fn held_up_as_its_run_ends(effect: DerivedHandle<()>) -> std::sync::mpsc::Sender<()> {
    use futures_core::Stream;
    let (waker, wakes, go_on) = holds_up_its_waking_thread();
    let mut context: std::task::Context<'_> = std::task::Context::from_waker(&waker);
    let mut states: Changes<lithia::State> = lithia::Readable::changes(&effect.node.state());
    drop(effect);
    assert!(std::pin::Pin::new(&mut states).poll_next(&mut context).is_ready(), "its state before its run");
    assert!(std::pin::Pin::new(&mut states).poll_next(&mut context).is_pending());
    tokio::task::yield_now().await; // delivers its creation
    wakes.recv().unwrap();
    go_on
}

/// A node support let go of starts no further run, though the thread that ended its last one is held up before it lets
/// go of the node (spec §7.2, Creator order; §10.2).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_node_let_go_of_starts_no_run_its_ending_run_keeps_it_alive_for() {
    let runs: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let rates: SourceHandle<u32> = node!(1);
    let price: SourceHandle<u32> = node!(2).scoped();
    let effect: DerivedHandle<()> = {
        let runs: Arc<AtomicUsize> = runs.clone();
        node!(|price, rates| {
            let _ = (price.get(), rates.get());
            runs.fetch_add(1, Ordering::SeqCst);
        })
    };
    let go_on: std::sync::mpsc::Sender<()> = held_up_as_its_run_ends(effect).await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    drop(price); // only the ending thread holds the effect now
    let written: SourceHandle<u32> = rates.clone();
    // A scope of its own: this one's stays open while the run ends.
    tokio::spawn(async move {
        written.set(2);
        lithia::flush().await;
    })
    .await
    .unwrap();
    drop(go_on);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1, "it ran on a write made after support let go of it");
}

/// `settled` waits until the thread that ended a run has let go of its node, so what a test then lets go of is freed at
/// once (spec §10.1, §11.3).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn settled_waits_until_an_ending_run_has_let_go_of_its_node() {
    let rates: SourceHandle<u32> = node!(1);
    let effect: DerivedHandle<()> = node!(|rates| {
        let _ = rates.get();
    });
    let go_on: std::sync::mpsc::Sender<()> = held_up_as_its_run_ends(effect).await;
    let mut settled = std::pin::pin!(lithia::testing::settled(&rates));
    let mut context: std::task::Context<'_> = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(settled.as_mut().poll(&mut context).is_pending(), "the ending thread still holds the node");
    drop(go_on);
    settled.await;
}

/// A node with a source it reads, once `settled` returned for it as its load landed; `then` got the source before that.
/// The thread that landed the load is still held up, with whatever it holds, until the sender drops.
async fn settled_as_its_load_lands(
    then: fn(&SourceHandle<u32>),
) -> (SourceHandle<u32>, DerivedHandle<u32>, std::sync::mpsc::Sender<()>) {
    let (polled, lands): (Arc<AtomicBool>, Arc<tokio::sync::Notify>) = Default::default();
    let id: SourceHandle<u32> = node!(1);
    let user: DerivedHandle<u32> = {
        let (polled, lands): (Arc<AtomicBool>, Arc<tokio::sync::Notify>) = (polled.clone(), lands.clone());
        node!(|id| {
            let (id, polled, lands): (u32, Arc<AtomicBool>, Arc<tokio::sync::Notify>) =
                (*id.get(), polled.clone(), lands.clone());
            emit {
                node: async move {
                    polled.store(true, Ordering::SeqCst);
                    lands.notified().await;
                    id
                },
            };
        })
    };
    lithia_test::until(|| polled.load(Ordering::SeqCst)).await;
    then(&id);
    lithia::flush().await;
    let (waker, wakes, go_on) = holds_up_its_waking_thread();
    let mut context: std::task::Context<'_> = std::task::Context::from_waker(&waker);
    {
        // Unconstrained: a spent budget would have this thread wake itself, and be held up.
        let mut settled = std::pin::pin!(tokio::task::unconstrained(lithia::testing::settled(&user)));
        assert!(settled.as_mut().poll(&mut context).is_pending(), "the load is yet to land");
        lands.notify_one();
        loop {
            wakes.recv().unwrap();
            if settled.as_mut().poll(&mut context).is_ready() {
                break;
            }
            go_on.send(()).unwrap();
        }
    }
    (id, user, go_on)
}

/// `settled` waits until the task of a load has let go of its node too, once the load has landed (spec §10.1, §11.3).
// One worker, so the run that hands the load over has ended once the load is polled.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 1))]
async fn settled_waits_until_a_load_s_task_has_let_go_of_its_node() {
    let (id, user, go_on): (SourceHandle<u32>, DerivedHandle<u32>, std::sync::mpsc::Sender<()>) =
        settled_as_its_load_lands(|_: &SourceHandle<u32>| {}).await;
    let mut values: Changes<u32> = user.changes();
    drop((user, id));
    let mut ended: Pin<&mut dyn Future<Output = ()>> = std::pin::pin!(async { while values.next().await.is_some() {} });
    let mut noop: std::task::Context<'_> = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(ended.as_mut().poll(&mut noop).is_ready(), "the load's task still holds the node");
    drop(go_on);
}

/// `settled` returns once a node that nothing can change is a constant, which it is as its load lands (spec §10.5, §11.3).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 1))]
async fn settled_waits_until_a_load_that_landed_has_its_node_at_rest() {
    let (_id, user, go_on): (SourceHandle<u32>, DerivedHandle<u32>, std::sync::mpsc::Sender<()>) =
        settled_as_its_load_lands(lithia::dispose).await;
    let mut values: Changes<u32> = user.changes();
    let mut ended: Pin<&mut dyn Future<Output = ()>> = std::pin::pin!(async { while values.next().await.is_some() {} });
    let mut noop: std::task::Context<'_> = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(ended.as_mut().poll(&mut noop).is_ready(), "its load's task goes on with the node");
    drop(go_on);
}

/// `settled` returns for a node disposed of before its first run was due, which has none any more (spec §10.5, §11.3).
#[lithia::test]
async fn settled_returns_for_a_node_disposed_of_as_soon_as_it_was_made() {
    let id: SourceHandle<u32> = node!(1);
    let user: DerivedHandle<u32> = node!(|id| *id.get());
    lithia::dispose(&user);
    let settled: Result<(), _> = tokio::time::timeout(Duration::from_secs(5), lithia::testing::settled(&user)).await;
    assert!(settled.is_ok(), "it waits for a run that never comes");
}

/// A reader not kept yet reaches nothing, so its node starts no run; kept, it brings the run the node owes, its first
/// too, by whichever way it is kept (spec §3.4, §7.2, Creator order).
#[lithia::test]
async fn a_reader_kept_late_brings_its_node_s_first_run() {
    let id: SourceHandle<u32> = node!(1);
    let runs: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let unread = |scoped_memo: bool| -> StateReader {
        let runs: Arc<AtomicUsize> = runs.clone();
        if scoped_memo {
            node!(async |id| {
                runs.fetch_add(1, Ordering::SeqCst);
                *id.get() + 1
            })
            .scoped()
            .node
            .state()
        } else {
            node!(async {
                runs.fetch_add(1, Ordering::SeqCst);
                5u32
            })
            .scoped()
            .node
            .state()
        }
    };
    for scoped_memo in [false, true] {
        for kept_by in ["a poll", "a clone", "a child", "a capture"] {
            runs.store(0, Ordering::SeqCst);
            let case: String = format!("scoped memo {scoped_memo}, kept by {kept_by}");
            let mut state: StateReader = unread(scoped_memo);
            lithia::flush().await;
            assert_eq!((runs.load(Ordering::SeqCst), *state.get()), (0, State::Pending), "{case}");
            let mut kept: Option<StateReader> = None;
            let mut child: Option<DerivedHandle<bool>> = None;
            match kept_by {
                "a poll" => assert!(state.next().await.is_some()),
                "a clone" => kept = Some(state.clone()),
                "a child" => child = Some(node!(|state| *state.get() == State::Ready)),
                _ => {
                    child = Some(node!(|id| {
                        let _ = id.get();
                        *state.get() == State::Ready
                    }));
                }
            }
            lithia::flush().await;
            lithia::testing::settled(&id).await;
            assert_eq!(runs.load(Ordering::SeqCst), 1, "{case}");
            assert!(kept.is_none_or(|kept: StateReader| *kept.get() == State::Ready), "{case}");
            // The child reruns as the state changes; the capture reads it only as `id` does.
            assert!(kept_by != "a child" || child.is_some_and(|child: DerivedHandle<bool>| *child.get()), "{case}");
        }
    }
}

/// A body that captures a reader not kept yet reaches its node through the capture alone: the reader it was cloned from
/// still keeps nothing, in memory or running (spec §3.4, §10.1).
#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_captured_reader_does_not_keep_the_one_it_was_cloned_from() {
    let id: SourceHandle<u32> = node!(1);
    let base: usize = lithia::testing::live_nodes().await;
    for as_dependency in [true, false] {
        let runs: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let counted: Arc<AtomicUsize> = runs.clone();
        let memo: DerivedHandle<u32> = node!(|id| {
            counted.fetch_add(1, Ordering::SeqCst);
            *id.get()
        })
        .scoped();
        lithia::flush().await;
        let state: StateReader = memo.node.state();
        drop(memo);
        let child: DerivedHandle<bool> = if as_dependency {
            node!(|state| *state.get() == State::Ready).scoped()
        } else {
            node!(|id| *id.get() > 0 && *state.get() == State::Ready).scoped()
        };
        id.set(2);
        lithia::flush().await;
        assert_eq!(runs.load(Ordering::SeqCst), 2, "the child reaches it, as a dependency: {as_dependency}");
        drop(child);
        lithia::testing::settled(&id).await;
        id.set(1);
        lithia::flush().await;
        assert_eq!(runs.load(Ordering::SeqCst), 2, "nothing reaches it, as a dependency: {as_dependency}");
        drop(state);
        lithia::testing::settled(&id).await;
        assert_eq!(lithia::testing::live_nodes().await, base);

        // A body that never ends holds its reader until its time is over, and so must not hold the node it reads by it.
        let input: SourceHandle<u32> = node!(1);
        let memo: DerivedHandle<u32> = node!(|input| *input.get()).scoped();
        let (at_its_wait, waits): (tokio::sync::mpsc::UnboundedSender<()>, _) = tokio::sync::mpsc::unbounded_channel();
        let mut waits: tokio::sync::mpsc::UnboundedReceiver<()> = waits;
        let watcher: DerivedHandle<()> = node!(async |memo| {
            let _ = memo.get();
            let state: StateReader = memo.node.state();
            if *as_dependency {
                node!(|state| {
                    let _ = state.get();
                });
            } else {
                node!(|memo| {
                    let _ = (memo.get(), state.get());
                });
            }
            let _ = at_its_wait.send(());
            std::future::pending::<()>().await;
            drop(state);
        });
        assert!(waits.recv().await.is_some());
        drop((input, memo, watcher));
        tokio::time::sleep(Duration::from_secs(11)).await;
        assert_eq!(lithia::testing::live_nodes().await, base, "as a dependency: {as_dependency}");
    }
}

/// A write that reached a node while nothing else did is not lost: the node runs on it once a handle or support reaches
/// it again, and support holds it as before (spec §7.2, Creator order; §10.1).
#[lithia::test]
async fn a_node_reached_again_runs_on_the_write_it_missed() {
    for by_support in [false, true] {
        let rates: SourceHandle<u32> = node!(1);
        let give: SourceHandle<bool> = node!(false);
        let price: SourceHandle<u32> = node!(2).scoped();
        let returned: Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = Arc::default();
        let given: Arc<std::sync::Mutex<Option<SourceHandle<u32>>>> = returned.clone();
        let _keeper: DerivedHandle<()> = node!(|give, price| {
            if *give.get() {
                *given.lock().unwrap() = Some(price.clone());
            }
        });
        let seen: Arc<std::sync::Mutex<Vec<u32>>> = Arc::default();
        let sees: Arc<std::sync::Mutex<Vec<u32>>> = seen.clone();
        let effect: DerivedHandle<()> = node!(|price, rates| {
            let _ = price.get();
            sees.lock().unwrap().push(*rates.get());
        });
        lithia::flush().await;
        let mut state: StateReader = effect.node.state();
        drop((effect, price));
        lithia::testing::settled(&rates).await;
        rates.set(5);
        lithia::flush().await;
        assert_eq!(*seen.lock().unwrap(), [1], "it ran for a reader that keeps nothing running");
        if !by_support {
            assert!(state.next().await.is_some());
            lithia::flush().await;
            assert_eq!(*seen.lock().unwrap(), [1, 5], "its reader is kept");
        }
        give.set(true);
        lithia::flush().await;
        assert!(returned.lock().unwrap().is_some());
        assert_eq!(*seen.lock().unwrap(), [1, 5], "by support: {by_support}");
        drop(state);
        rates.set(9);
        lithia::flush().await;
        assert_eq!(*seen.lock().unwrap(), [1, 5, 9], "support holds it");
    }
}

/// A scoped node let go of before its first run still has the last value of a parent disposed of meanwhile to run on.
#[lithia::test]
async fn a_node_reached_again_runs_on_the_last_value_of_a_parent_it_lost() {
    let x: SourceHandle<u32> = node!(1);
    let doubled: DerivedHandle<u32> = node!(async |x| *x.get() * 2).scoped();
    let state: StateReader = doubled.node.state();
    drop(doubled);
    x.set(5);
    lithia::dispose(&x);
    let again: StateReader = state.clone();
    lithia::flush().await;
    lithia_test::until(|| *again.get() != State::Pending).await;
    assert_eq!(*again.get(), State::Ready);
}
