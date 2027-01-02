// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! When and where a `Drop` runs: gathers, closures, and the runtime of the node a value came from (spec §10.3).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::until;

/// Sets its flag when dropped.
pub(crate) struct Flags(pub(crate) Arc<AtomicBool>);

impl Drop for Flags {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl PartialEq for Flags {
    fn eq(&self, _: &Flags) -> bool {
        false
    }
}

type Seen = Arc<Mutex<Vec<Option<tokio::runtime::Id>>>>;

type Held = Arc<Mutex<Option<SourceHandle<Flags>>>>;

/// Notes, when dropped, which runtime it dropped on.
#[derive(Default)]
struct DropsOn(Seen);

impl Drop for DropsOn {
    fn drop(&mut self) {
        let on: Option<tokio::runtime::Id> =
            tokio::runtime::Handle::try_current().ok().map(|h: tokio::runtime::Handle| h.id());
        self.0.lock().unwrap().push(on);
    }
}

impl PartialEq for DropsOn {
    fn eq(&self, _: &DropsOn) -> bool {
        false
    }
}

fn two_runtimes() -> (tokio::runtime::Runtime, tokio::runtime::Runtime) {
    let build = || -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
    };
    (build(), build())
}

/// `live_nodes` waits for a drop another thread has gathered and not yet run.
#[lithia::test]
async fn live_nodes_waits_for_a_drop_gathered_on_another_thread() {
    let dropped: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let x: SourceHandle<u32> = node!(0);
    let holder: SourceHandle<Flags> = node!(Flags(dropped.clone()));
    let (queued, open): (Arc<AtomicBool>, Arc<AtomicBool>) = (Arc::new(AtomicBool::new(false)), Arc::default());
    let (runtime, writer, gate, signal): (tokio::runtime::Handle, SourceHandle<u32>, Arc<AtomicBool>, Arc<AtomicBool>) =
        (tokio::runtime::Handle::current(), x.clone(), open.clone(), queued.clone());
    let holding: std::thread::JoinHandle<()> = std::thread::spawn(move || {
        let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
        let mut holder: Option<SourceHandle<Flags>> = Some(holder);
        writer.update(move |v: &u32| {
            drop(holder.take()); // its value's drop waits for the closure's end
            signal.store(true, Ordering::SeqCst);
            while !gate.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            *v + 1
        });
    });
    until(|| queued.load(Ordering::SeqCst)).await;
    let waited: Result<usize, tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_millis(100), lithia::testing::live_nodes()).await;
    let dropped_early: bool = dropped.load(Ordering::SeqCst);
    open.store(true, Ordering::SeqCst);
    holding.join().unwrap();
    assert!(waited.is_err() && !dropped_early, "live_nodes returned while a drop was still queued");
    let _ = lithia::testing::live_nodes().await;
    assert!(dropped.load(Ordering::SeqCst));
}

/// A value a body lets go of drops once its poll has ended, not while the body still runs.
#[lithia::test]
async fn a_drop_gathered_in_a_run_waits_for_the_end_of_its_poll() {
    let dropped: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let trigger: SourceHandle<u32> = node!(0);
    let held: Held = Arc::new(Mutex::new(Some(node!(Flags(dropped.clone())))));
    let early: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let (cell, flag, seen): (Held, Arc<AtomicBool>, Arc<AtomicUsize>) = (held, dropped.clone(), early.clone());
    let body: DerivedHandle<()> = node!(|trigger| {
        let _ = trigger.get();
        let taken: Option<SourceHandle<Flags>> = cell.lock().unwrap().take();
        if taken.is_some() {
            drop(taken);
            seen.store(if flag.load(Ordering::SeqCst) { 2 } else { 1 }, Ordering::SeqCst);
        }
    });
    lithia::flush().await;
    let _ = lithia::testing::live_nodes().await;
    assert_eq!(early.load(Ordering::SeqCst), 1, "the value dropped while the body that let it go still ran");
    assert!(dropped.load(Ordering::SeqCst));
    drop(body);
}

/// Values of two runtimes let go of in one closure drop each on its own node's runtime.
#[test]
fn drops_gathered_together_run_on_their_nodes_runtimes() {
    let (rt_a, rt_b): (tokio::runtime::Runtime, tokio::runtime::Runtime) = two_runtimes();
    let (a_id, b_id): (tokio::runtime::Id, tokio::runtime::Id) = (rt_a.handle().id(), rt_b.handle().id());
    let (seen_a, seen_b): (Seen, Seen) = (Seen::default(), Seen::default());
    let x: SourceHandle<u32> = rt_a.block_on(async { node!(0) });
    let on_a: SourceHandle<DropsOn> = rt_a.block_on(async { node!(DropsOn(seen_a.clone())) });
    let on_b: SourceHandle<DropsOn> = rt_b.block_on(async { node!(DropsOn(seen_b.clone())) });
    let mut held: Option<(SourceHandle<DropsOn>, SourceHandle<DropsOn>)> = Some((on_a, on_b));
    rt_a.block_on(async {
        x.update(move |v: &u32| {
            drop(held.take()); // both values wait for the closure's end, in one gather
            *v + 1
        });
        let _ = lithia::testing::live_nodes().await;
    });
    assert_eq!((seen_a.lock().unwrap().clone(), seen_b.lock().unwrap().clone()), (vec![Some(a_id)], vec![Some(b_id)]));
}

/// A value `equals` discards drops on its node's runtime, as the one it replaces does.
#[test]
fn a_discarded_value_drops_on_its_nodes_runtime() {
    let (rt_a, rt_b): (tokio::runtime::Runtime, tokio::runtime::Runtime) = two_runtimes();
    let b_id: tokio::runtime::Id = rt_b.handle().id();
    let seen: Seen = Seen::default();
    let source: SourceHandle<DropsOn> =
        rt_b.block_on(async { node!(DropsOn(seen.clone()), { equals: |_: &DropsOn, _: &DropsOn| true }) });
    rt_a.block_on(async {
        source.set(DropsOn(seen.clone())); // equal: this value is discarded
        let _ = lithia::testing::live_nodes().await;
    });
    assert_eq!(*seen.lock().unwrap(), vec![Some(b_id)]);
}

/// An output a write finds equal, or an emit replaces, drops its value on the host-node's runtime.
#[test]
fn values_of_outputs_drop_on_their_host_nodes_runtime() {
    let (rt_a, rt_b): (tokio::runtime::Runtime, tokio::runtime::Runtime) = two_runtimes();
    let b_id: tokio::runtime::Id = rt_b.handle().id();
    let (equal, replaced): (Seen, Seen) = (Seen::default(), Seen::default());
    let kept: Seen = equal.clone();
    let source =
        rt_b.block_on(async { node!((x { init: DropsOn(kept.clone()), equals: |_: &DropsOn, _: &DropsOn| true }) {}) });
    let trigger: SourceHandle<u32> = rt_b.block_on(async { node!(0) });
    let fed: Seen = replaced.clone();
    let derived = rt_b.block_on(async {
        node!(|trigger| (out { equals: |_: &DropsOn, _: &DropsOn| false }) {
            let _ = trigger.get();
            emit { out: DropsOn(fed.clone()) };
        })
    });
    rt_a.block_on(async {
        lithia::flush().await;
        source.x.set(DropsOn(equal.clone())); // equal: discarded
        trigger.set(1); // the run's emit replaces the creation run's
        lithia::flush().await;
        let _ = lithia::testing::live_nodes().await;
    });
    assert_eq!(*equal.lock().unwrap(), vec![Some(b_id)]);
    assert_eq!(*replaced.lock().unwrap(), vec![Some(b_id)]);
    drop(derived);
}

/// Spawns a task when dropped, which notes the runtime it runs on.
struct SpawnsOnDrop(Seen);

impl Drop for SpawnsOnDrop {
    fn drop(&mut self) {
        let seen: Seen = self.0.clone();
        tokio::spawn(async move { seen.lock().unwrap().push(Some(tokio::runtime::Handle::current().id())) });
    }
}

impl PartialEq for SpawnsOnDrop {
    fn eq(&self, _: &SpawnsOnDrop) -> bool {
        false
    }
}

/// An output's value of a freed host-node drops on the node's runtime, so its `Drop` may spawn, though its `disposed`
/// would have a ghost keep it (spec §10.3).
#[test]
fn an_output_of_a_freed_host_node_drops_on_its_nodes_runtime() {
    let rt: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let id: tokio::runtime::Id = rt.handle().id();
    let seen: Seen = Seen::default();
    let host = rt.block_on(async {
        let host = node!((out { init: SpawnsOnDrop(seen.clone()), disposed: lithia::options::disposed::MASK }) {});
        lithia::flush().await;
        host
    });
    // The last handle goes on this thread, which is in no runtime.
    drop(host);
    until_blocking(|| !seen.lock().unwrap().is_empty());
    assert_eq!(*seen.lock().unwrap(), vec![Some(id)]);
}

/// Panics when dropped, with the marker its test looks for.
struct PanicsWhenFreed(&'static str);

impl Drop for PanicsWhenFreed {
    fn drop(&mut self) {
        panic!("{}", self.0);
    }
}

impl PartialEq for PanicsWhenFreed {
    fn eq(&self, _: &PanicsWhenFreed) -> bool {
        false
    }
}

/// A panic in the drop of a freed host-node's output value is reported, not raised where the last handle goes.
#[lithia::test]
async fn an_output_of_a_freed_host_node_whose_drop_panics_is_reported_not_raised() {
    let _ = lithia_test::events();
    let host = node!((out { init: PanicsWhenFreed("freed-output-probe-7731") }) {});
    lithia::flush().await;
    drop(host);
    let _ = lithia::testing::live_nodes().await;
    let reported: Option<lithia_test::Captured> = lithia_test::find(
        tracing::Level::WARN,
        &["a dropped value panicked", "freed-output-probe-7731"],
        Duration::from_secs(5),
    )
    .await;
    assert!(reported.is_some(), "the panic was not reported");
}

/// A comparator that owns `owned`, and finds two values of the same parity equal.
fn owning<T: Send + Sync + 'static>(owned: T) -> impl Fn(&u32, &u32) -> bool + Send + Sync + 'static {
    move |a: &u32, b: &u32| {
        std::hint::black_box(&owned);
        a % 2 == b % 2
    }
}

/// An output's comparator of a freed host-node drops on the node's runtime, so what it owns may spawn (spec §10.3).
#[test]
fn a_freed_host_nodes_output_comparator_drops_on_its_nodes_runtime() {
    let rt: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let id: tokio::runtime::Id = rt.handle().id();
    let seen: Seen = Seen::default();
    let host = rt.block_on(async {
        let host = node!((out { init: 1u32, equals: owning(SpawnsOnDrop(seen.clone())) }) {});
        host.out.set(3); // equal by the comparator
        assert_eq!(*host.out.get(), 1);
        host.out.set(4);
        assert_eq!(*host.out.get(), 4);
        lithia::flush().await;
        host
    });
    assert!(seen.lock().unwrap().is_empty(), "the output still holds its comparator");
    // The last handle goes on this thread, which is in no runtime.
    drop(host);
    until_blocking(|| !seen.lock().unwrap().is_empty());
    assert_eq!(*seen.lock().unwrap(), vec![Some(id)]);
}

/// A panic in the drop of what a freed host-node's output comparator owns is reported, not raised.
#[lithia::test]
async fn a_freed_host_nodes_output_comparator_whose_drop_panics_is_reported_not_raised() {
    let _ = lithia_test::events();
    let owned: PanicsWhenFreed = PanicsWhenFreed("freed-comparator-probe-3862");
    let host = node!((out { init: 1u32, equals: owning(owned) }) {});
    lithia::flush().await;
    drop(host);
    let _ = lithia::testing::live_nodes().await;
    let reported: Option<lithia_test::Captured> = lithia_test::find(
        tracing::Level::WARN,
        &["a dropped value panicked", "freed-comparator-probe-3862"],
        Duration::from_secs(5),
    )
    .await;
    assert!(reported.is_some(), "the panic was not reported");
}

/// A disposed host-node's output comparator drops as a freed one's does, once its last handle goes.
#[test]
fn a_disposed_host_nodes_output_comparator_drops_on_its_nodes_runtime() {
    let rt: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let id: tokio::runtime::Id = rt.handle().id();
    let seen: Seen = Seen::default();
    let host = rt.block_on(async {
        let host = node!((out { init: 1u32, equals: owning(SpawnsOnDrop(seen.clone())) }) {});
        lithia::flush().await;
        lithia::dispose(&host);
        host
    });
    drop(host);
    until_blocking(|| !seen.lock().unwrap().is_empty());
    assert_eq!(*seen.lock().unwrap(), vec![Some(id)]);
}

/// A value whose drop lets go of a node, and notes whether that node's value had dropped by the time it returned.
struct LetsGo {
    inner: Option<SourceHandle<Flags>>,
    inner_dropped: Arc<AtomicBool>,
    seen: Arc<AtomicBool>,
}

impl Drop for LetsGo {
    fn drop(&mut self) {
        drop(self.inner.take());
        self.seen.store(self.inner_dropped.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

/// What a `Drop` lets go of waits in the loop that runs the drops: they never recurse into one another.
#[lithia::test]
async fn a_drop_that_lets_go_of_a_value_does_not_run_that_drop_inside_itself() {
    let (inner_dropped, seen): (Arc<AtomicBool>, Arc<AtomicBool>) = (Arc::default(), Arc::new(AtomicBool::new(true)));
    let inner: SourceHandle<Flags> = node!(Flags(inner_dropped.clone()), { no_equals });
    let outer: SourceHandle<LetsGo> =
        node!(LetsGo { inner: Some(inner), inner_dropped: inner_dropped.clone(), seen: seen.clone() }, { no_equals });
    drop(outer);
    let _ = lithia::testing::live_nodes().await;
    assert!(inner_dropped.load(Ordering::SeqCst), "the inner value drops in the end");
    assert!(!seen.load(Ordering::SeqCst), "the inner value dropped inside the drop that let it go");
}

/// Nodes a body made hold their parents in a chain: letting go of them all never recurses.
#[lithia::test]
async fn a_chain_a_body_made_frees_without_recursion() {
    const LENGTH: usize = if cfg!(miri) { 600 } else { 6_000 }; // 6 000 take Miri hours
    let trigger: SourceHandle<u32> = node!(0);
    let creator: DerivedHandle<()> = node!(|trigger| {
        let mut tail: DerivedHandle<u64> = node!(|trigger| u64::from(*trigger.get()));
        for _ in 0..LENGTH {
            let previous: DerivedHandle<u64> = tail.clone();
            tail = node!(|previous| *previous.get() + 1);
        }
    });
    lithia::flush().await;
    let made: usize = lithia::testing::live_nodes().await;
    // The last handle goes on a thread with a small stack: freeing the chain recursively would overflow it.
    let runtime: tokio::runtime::Handle = tokio::runtime::Handle::current();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
            drop(creator);
            drop(trigger); // its node supported the creator, which supported what it made
        })
        .expect("a thread")
        .join()
        .expect("the chain is let go of without overflowing the stack");
    let freed: Result<(), tokio::time::error::Elapsed> = tokio::time::timeout(Duration::from_secs(15), async {
        while lithia::testing::live_nodes().await > made - LENGTH {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(freed.is_ok(), "live nodes: {} of {made}", lithia::testing::live_nodes().await);
}

/// A chain below a node that is over turns constant link by link, which never recurses: below a scoped source whose last
/// handle goes, and below one disposed of (spec §10.2, §10.5).
#[lithia::test]
async fn a_chain_turns_constant_without_recursion() {
    const LENGTH: usize = if cfg!(miri) { 100 } else { 1_000 };
    for disposed in [false, true] {
        let before: usize = lithia::testing::live_nodes().await;
        let first: SourceHandle<u64> = if disposed { node!(1) } else { node!(1).scoped() };
        let mut last: DerivedHandle<u64> = node!(|first| *first.get());
        for _ in 0..LENGTH {
            let previous: DerivedHandle<u64> = last;
            last = node!(|previous| *previous.get() + 1);
        }
        lithia::flush().await;
        let runtime: tokio::runtime::Handle = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || {
                let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
                if disposed {
                    lithia::dispose(&first);
                }
                drop((first, last));
            })
            .expect("a thread")
            .join()
            .expect("the chain is let go of without overflowing the stack");
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, before, "disposed of: {disposed}");
    }
}

/// A value a node's body captures drops on the node's runtime when the node is freed from another (spec §10.3).
#[test]
fn a_value_a_nodes_body_captures_drops_on_its_nodes_runtime() {
    let rt_b: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let b_id: tokio::runtime::Id = rt_b.handle().id();
    let seen: Seen = Seen::default();
    let input: SourceHandle<u32> = rt_b.block_on(async { node!(1) });
    let captured: Arc<DropsOn> = Arc::new(DropsOn(seen.clone()));
    let child: DerivedHandle<u32> = rt_b.block_on(async {
        let child: DerivedHandle<u32> = node!(|input| {
            let _held: &Arc<DropsOn> = captured;
            *input.get() + 1
        });
        lithia::flush().await;
        child
    });
    drop(captured);
    assert_eq!(*child.get(), 2);
    assert!(seen.lock().unwrap().is_empty(), "the node's body still holds it");
    // Neither disposed nor kept by a parent: the last handle goes on this thread, which is in no runtime.
    drop(input);
    drop(child);
    until_blocking(|| !seen.lock().unwrap().is_empty());
    assert_eq!(seen.lock().unwrap().clone(), vec![Some(b_id)]);
}

/// Waits for a drop another thread has gathered and not yet run.
fn until_blocking(done: impl Fn() -> bool) {
    let deadline: std::time::Instant = std::time::Instant::now() + Duration::from_secs(10);
    while !done() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
}
