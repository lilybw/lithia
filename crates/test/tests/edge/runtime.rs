// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Runtimes, flavours and shutdown (spec §11.3).

use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, State, node};

#[test]
fn a_run_whose_runtime_shut_down_fails_its_node() {
    let runtime: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let (n, sleepy): (SourceHandle<u32>, DerivedHandle<u32>) = runtime.block_on(async {
        let n: SourceHandle<u32> = node!(1);
        let sleepy: DerivedHandle<u32> = node!(async |n| {
            tokio::time::sleep(Duration::from_secs(60)).await;
            *n.get()
        });
        tokio::time::sleep(Duration::from_millis(20)).await; // let the run start and suspend
        (n, sleepy)
    });
    drop(runtime);
    assert_eq!(sleepy.node.state().get(), State::Failed);
    match &*sleepy.node.error().get() {
        Some(failure) => assert_eq!(failure.message, "runtime shut down"),
        None => panic!("a failed node holds its failure"),
    }
    assert_eq!(*n.get(), 1);
}

#[test]
fn a_runtime_shutting_down_fails_the_strict_children_of_its_runs() {
    let runtime: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let (n, sleepy, strict): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<u32>) = runtime.block_on(async {
        let n: SourceHandle<u32> = node!(1);
        let sleepy: DerivedHandle<u32> = node!(async |n| {
            tokio::time::sleep(Duration::from_secs(60)).await;
            *n.get()
        });
        let strict: DerivedHandle<u32> = node!(|sleepy| *sleepy.get(), { resilience: NONE });
        for _ in 0..500 {
            // Until sleepy suspends and strict has run on its item.
            if strict.node.state().get() == State::Ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (n, sleepy, strict)
    });
    assert!(strict.node.state().get() == State::Ready);
    drop(runtime);
    assert!(sleepy.node.state().get() == State::Failed);
    assert_eq!(strict.node.state().get(), State::Failed);
    match &*strict.node.error().get() {
        Some(failure) => assert_eq!(failure.message, "parent failed"),
        None => panic!("a failed node holds its failure"),
    }
    assert_eq!(*n.get(), 1);
}

#[test]
fn a_derived_node_needs_a_runtime() {
    let n: SourceHandle<u32> = node!(1); // source nodes need none
    let created: std::thread::Result<DerivedHandle<u32>> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| node!(|n| *n.get())));
    assert!(created.is_err(), "as tokio::spawn would, creation without a runtime panics");
}

/// A source takes the runtime it is made in whatever its value's type, so a thread outside it can load it (spec §11.3).
#[test]
fn a_source_of_any_type_is_loaded_from_outside_its_runtime() {
    let runtime: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("a runtime");
    let (number, words): (SourceHandle<u32>, SourceHandle<Vec<String>>) =
        runtime.block_on(async { (node!(1), node!(Vec::new())) });
    let fields = runtime.block_on(async { node!(left: 1u32, right: 2u32) });
    number.load(async { 5 });
    words.try_load(async { vec![String::from("a")] }).expect("a live node");
    fields.left.load(async { 7 });
    runtime.block_on(lithia_test::until(|| (*number.get(), words.get().len(), *fields.left.get()) == (5, 1, 7)));
}

#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn the_current_thread_flavour_works() {
    let a: SourceHandle<u32> = node!(2);
    let squared: DerivedHandle<u32> = node!(|a| *a.get() * *a.get());
    lithia::flush().await;
    a.set(3);
    lithia::flush().await;
    assert_eq!(*squared.get(), 9);
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 1))]
async fn spawn_blocking_outside_bodies_delivers_in_the_caller_scope() {
    let a: SourceHandle<u32> = node!(0);
    let doubled: DerivedHandle<u32> = node!(|a| *a.get() * 2);
    let writer: SourceHandle<u32> = a.clone();
    lithia::spawn_blocking(move || writer.set(21)).await.unwrap();
    lithia::flush().await;
    assert_eq!(*doubled.get(), 42);
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_wide_fan_out_runs_every_child_once_per_write() {
    // More ready children than the workers' runner tasks hold, so they are packed (spec §11.4, step 4).
    const WIDTH: usize = 1000;
    let runs: std::sync::Arc<std::sync::atomic::AtomicUsize> = Default::default();
    let hub: SourceHandle<u64> = node!(0);
    let children: Vec<DerivedHandle<u64>> = (0..WIDTH)
        .map(|_| {
            let runs: std::sync::Arc<std::sync::atomic::AtomicUsize> = runs.clone();
            node!(|hub| {
                runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                *hub.get() * 2
            })
        })
        .collect();
    lithia::flush().await;
    for round in 1..=3u64 {
        hub.set(round);
        lithia::flush().await;
        assert!(children.iter().all(|child: &DerivedHandle<u64>| *child.get() == round * 2));
    }
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 4 * WIDTH, "first runs and three writes");
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_chain_longer_than_one_task_runs_in_order() {
    // Past one task's budget the chain goes on in another task, still in order.
    let source: SourceHandle<u64> = node!(0);
    let mut tail: DerivedHandle<u64> = node!(|source| *source.get() + 1);
    let mut chain: Vec<DerivedHandle<u64>> = Vec::new();
    for _ in 1..300 {
        let previous: DerivedHandle<u64> = tail.clone();
        chain.push(previous.clone());
        tail = node!(|previous| *previous.get() + 1);
    }
    lithia::flush().await;
    for round in [10u64, 1000, 7] {
        source.set(round);
        lithia::flush().await;
        assert_eq!(*tail.get(), round + 300);
    }
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_panic_on_the_fast_path_fails_only_its_node() {
    let a: SourceHandle<u32> = node!(1);
    let p: DerivedHandle<u32> = node!(|a| {
        assert!(*a.get() != 2, "two is refused");
        *a.get() * 10
    });
    let q: DerivedHandle<u32> = node!(|p| *p.get() + 1);
    let s: DerivedHandle<u32> = node!(|a| *a.get() + 100);
    let t: DerivedHandle<u32> = node!(|s| *s.get() * 2);
    lithia::flush().await;
    a.set(2);
    lithia::flush().await;
    assert!(p.node.state().get() == State::Failed);
    assert_eq!((*s.get(), *t.get()), (102, 204), "runs after the panic still ran");
    a.set(3);
    lithia::flush().await;
    assert_eq!((*p.get(), *q.get(), *s.get(), *t.get()), (30, 31, 103, 206));
}

#[test]
fn bodies_run_on_their_own_runtime_on_the_fast_path_too() {
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<(bool, tokio::runtime::Id)>>>;
    /// A child of `parent` made on `runtime`, noting where each of its runs ran.
    fn record(
        runtime: &tokio::runtime::Runtime,
        on_a: bool,
        parent: &DerivedHandle<u32>,
        seen: &Seen,
    ) -> DerivedHandle<u32> {
        let seen: Seen = seen.clone();
        let parent: DerivedHandle<u32> = parent.clone();
        runtime.block_on(async {
            node!(|parent| {
                seen.lock().unwrap().push((*on_a, tokio::runtime::Handle::current().id()));
                *parent.get()
            })
        })
    }
    let rt_a: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let rt_b: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (a_id, b_id): (tokio::runtime::Id, tokio::runtime::Id) = (rt_a.handle().id(), rt_b.handle().id());
    let seen: Seen = Default::default();
    let hub: SourceHandle<u32> = rt_a.block_on(async { node!(0) });
    let top: DerivedHandle<u32> = rt_a.block_on(async { node!(|hub| *hub.get()) });
    // Children of one node, half on each runtime: a run on one runtime readies runs of both.
    let children: Vec<DerivedHandle<u32>> = (0..40)
        .map(
            |i: usize| {
                if i.is_multiple_of(2) { record(&rt_a, true, &top, &seen) } else { record(&rt_b, false, &top, &seen) }
            },
        )
        .collect();
    // And a chain crossing over, one run at a time.
    let middle: DerivedHandle<u32> = rt_a.block_on(async { node!(|hub| *hub.get() + 1) });
    let across: DerivedHandle<u32> = record(&rt_b, false, &middle, &seen);
    rt_a.block_on(async { lithia::flush().await });
    rt_b.block_on(async { lithia::flush().await });
    rt_a.block_on(async {
        hub.set(5);
        lithia::flush().await;
    });
    rt_b.block_on(async { lithia::flush().await });
    assert!(children.iter().all(|child: &DerivedHandle<u32>| *child.get() == 5));
    assert_eq!(*across.get(), 6);
    let seen: Vec<(bool, tokio::runtime::Id)> = seen.lock().unwrap().clone();
    assert!(seen.len() >= 40, "every child ran for the write");
    assert!(seen.iter().all(|(on_a, id): &(bool, tokio::runtime::Id)| *id == if *on_a { a_id } else { b_id }));
}

#[test]
fn ready_runs_packed_for_a_runtime_that_shuts_down_fail_like_runs() {
    // A runtime with no thread of its own polls nothing outside `block_on`, so the runner tasks
    // a write packs stay queued until it shuts down.
    let runtime: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (hub, children): (SourceHandle<u32>, Vec<DerivedHandle<u32>>) = runtime.block_on(async {
        let hub: SourceHandle<u32> = node!(1);
        let children: Vec<DerivedHandle<u32>> = (0..40).map(|_| node!(|hub| *hub.get())).collect();
        lithia::flush().await;
        (hub, children)
    });
    hub.set(2); // from outside the runtime: its runs are queued there
    drop(runtime);
    for child in &children {
        assert_eq!(child.node.state().get(), State::Failed);
        match &*child.node.error().get() {
            Some(failure) => assert_eq!(failure.message, "runtime shut down"),
            None => panic!("a failed node holds its failure"),
        }
    }
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_body_blocking_on_flush_does_not_wait_for_its_own_poll_to_end() {
    let input: SourceHandle<u32> = node!(0);
    let out: SourceHandle<u32> = node!(0);
    let doubled: DerivedHandle<u32> = node!(|out| *out.get() * 2);
    let _blocker: DerivedHandle<()> = node!(|input| {
        let value: u32 = *input.get();
        if value > 0 {
            out.set(value);
            // Waits for `doubled`, which the write readied while this body polls.
            tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(lithia::flush()));
        }
    });
    lithia::flush().await;
    input.set(5);
    let flushed: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(5), lithia::flush()).await;
    assert!(flushed.is_ok(), "the body's flush waited for a run queued behind its own poll");
    assert_eq!(*doubled.get(), 10);
}

/// Records the thread each run of a node runs on.
type Threads = std::sync::Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>;

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_flush_runs_the_synchronous_runs_its_write_readies_on_its_own_thread() {
    let threads: Threads = Threads::default();
    let a: SourceHandle<u32> = node!(0);
    let (seen_b, seen_c): (Threads, Threads) = (threads.clone(), threads.clone());
    let b: DerivedHandle<u32> = node!(|a| {
        seen_b.lock().unwrap().push(std::thread::current().id());
        *a.get() + 1
    });
    let c: DerivedHandle<u32> = node!(|b| {
        seen_c.lock().unwrap().push(std::thread::current().id());
        *b.get() * 10
    });
    lithia::flush().await;
    threads.lock().unwrap().clear();
    a.set(1);
    lithia::flush().await;
    assert_eq!(*c.get(), 20);
    let here: std::thread::ThreadId = std::thread::current().id();
    let ran: Vec<std::thread::ThreadId> = threads.lock().unwrap().clone();
    assert_eq!(ran, vec![here, here], "the writer runs what its write readies (spec §11.4, step 4)");
}

/// How long a body or the gate's thread waits before it gives up and counts a miss.
const GATE: Duration = Duration::from_secs(5);

/// Writes each test of a body blocked outside the graph makes.
const ROUNDS: u32 = 2;

/// Something outside the graph that bodies block on: a thread of the test's opens it for each
/// round once a body has arrived for it, whatever the other bodies do (spec §11).
#[derive(Default)]
struct Gate {
    /// The last round a body arrived for, and the last round opened.
    rounds: std::sync::Mutex<(u32, u32)>,
    changed: std::sync::Condvar,
    missed: std::sync::atomic::AtomicU32,
}

impl Gate {
    /// Arrives for `round` and blocks, through `block_in_place`, until the gate opens for it.
    fn pass(&self, round: u32) {
        tokio::task::block_in_place(|| {
            let mut rounds: std::sync::MutexGuard<'_, (u32, u32)> = self.rounds.lock().unwrap();
            rounds.0 = rounds.0.max(round);
            self.changed.notify_all();
            let (_rounds, waited): (std::sync::MutexGuard<'_, (u32, u32)>, std::sync::WaitTimeoutResult) =
                self.changed.wait_timeout_while(rounds, GATE, |rounds: &mut (u32, u32)| rounds.1 < round).unwrap();
            if waited.timed_out() {
                self.missed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }

    /// Opens each round, on a thread outside the runtime, once a body has arrived for it.
    fn open_each_round(gate: std::sync::Arc<Gate>) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            for round in 1..=ROUNDS {
                let rounds: std::sync::MutexGuard<'_, (u32, u32)> = gate.rounds.lock().unwrap();
                let (mut rounds, waited): (std::sync::MutexGuard<'_, (u32, u32)>, std::sync::WaitTimeoutResult) =
                    gate.changed.wait_timeout_while(rounds, GATE, |rounds: &mut (u32, u32)| rounds.0 < round).unwrap();
                if waited.timed_out() {
                    gate.missed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                rounds.1 = round;
                gate.changed.notify_all();
            }
        })
    }
}

/// How a test's write reaches the siblings that block at the gate.
#[derive(Clone, Copy)]
enum Write {
    /// The caller writes and awaits `flush`, whose writer runs what the write readies.
    Flush,
    /// A task writes and ends without `flush`: its poll's end readies the siblings into one runner task.
    Ended,
}

/// Three siblings block at the gate on every write: the first to run blocks with the others held
/// behind it, and once the gate opens it returns and they run (spec §11, §11.4 step 4).
async fn held_behind_a_blocked_body(write: Write) {
    let gate: std::sync::Arc<Gate> = std::sync::Arc::default();
    let a: SourceHandle<u32> = node!(0);
    let siblings: Vec<DerivedHandle<u32>> = (0..3)
        .map(|_: u32| -> DerivedHandle<u32> {
            let gate: std::sync::Arc<Gate> = gate.clone();
            node!(|a| {
                let round: u32 = *a.get();
                if round > 0 {
                    gate.pass(round);
                }
                round
            })
        })
        .collect();
    lithia::flush().await;
    let opener: std::thread::JoinHandle<()> = Gate::open_each_round(gate.clone());
    for round in 1..=ROUNDS {
        match write {
            Write::Flush => {
                a.set(round);
                lithia::flush().await;
            }
            Write::Ended => {
                let input: SourceHandle<u32> = a.clone();
                lithia::spawn(async move {
                    input.set(round);
                })
                .await
                .unwrap();
                for sibling in &siblings {
                    lithia::testing::settled(sibling).await;
                }
            }
        }
        let values: Vec<u32> = siblings.iter().map(|sibling: &DerivedHandle<u32>| *sibling.get()).collect();
        assert_eq!(values, [round; 3], "every sibling runs once the blocked body returns");
    }
    opener.join().unwrap();
    assert_eq!(gate.missed.load(std::sync::atomic::Ordering::Relaxed), 0, "a wait at the gate timed out");
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn runs_a_writer_holds_behind_a_blocked_body_run_once_it_returns() {
    held_behind_a_blocked_body(Write::Flush).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 1))]
async fn runs_a_writer_holds_behind_a_blocked_body_run_once_it_returns_on_one_worker() {
    held_behind_a_blocked_body(Write::Flush).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 1))]
async fn runs_a_writer_on_the_only_worker_holds_behind_a_blocked_body_run_once_it_returns() {
    lithia::spawn(held_behind_a_blocked_body(Write::Flush)).await.unwrap();
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn runs_a_runner_task_holds_behind_a_blocked_body_run_once_it_returns() {
    held_behind_a_blocked_body(Write::Ended).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 1))]
async fn runs_a_runner_task_holds_behind_a_blocked_body_run_once_it_returns_on_one_worker() {
    held_behind_a_blocked_body(Write::Ended).await;
}

/// A `flush` polled by hand.
type Flush = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// Polls `flush` once, as a `select!` would.
async fn poll_once(flush: &mut Flush) -> std::task::Poll<()> {
    std::future::poll_fn(|cx: &mut std::task::Context<'_>| std::task::Poll::Ready(flush.as_mut().poll(cx))).await
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_flush_yields_once_its_budget_is_spent_and_keeps_its_runs() {
    let threads: Threads = Threads::default();
    let a: SourceHandle<u32> = node!(0);
    let first: DerivedHandle<u32> = node!(|a| *a.get());
    let tail: DerivedHandle<u32> = (0..300).fold(first, |prev: DerivedHandle<u32>, _: u32| -> DerivedHandle<u32> {
        let seen: Threads = threads.clone();
        node!(|prev| {
            seen.lock().unwrap().push(std::thread::current().id());
            *prev.get() + 1
        })
    });
    lithia::flush().await;
    threads.lock().unwrap().clear();
    // tokio's budget of 128 a poll runs out partway down the chain (spec §11.4, step 4).
    a.set(1);
    let mut flush: Flush = Box::pin(lithia::flush());
    assert!(poll_once(&mut flush).await.is_pending());
    flush.await;
    assert_eq!(*tail.get(), 301);
    let here: std::thread::ThreadId = std::thread::current().id();
    let ran: Vec<std::thread::ThreadId> = threads.lock().unwrap().clone();
    assert_eq!(ran, vec![here; 300], "the writer goes on with the runs it keeps once it has yielded");
    // Dropped while it holds a run, it hands the run on.
    a.set(2);
    let mut dropped: Flush = Box::pin(lithia::flush());
    assert!(poll_once(&mut dropped).await.is_pending());
    drop(dropped);
    lithia::testing::settled(&tail).await;
    assert_eq!(*tail.get(), 302);
}

#[lithia::main]
async fn writer_held_under_main() {
    held_behind_a_blocked_body(Write::Flush).await;
}

#[lithia::main(tokio::main(worker_threads = 1))]
async fn writer_held_under_main_on_one_worker() {
    held_behind_a_blocked_body(Write::Flush).await;
}

#[lithia::main]
async fn runner_held_under_main() {
    held_behind_a_blocked_body(Write::Ended).await;
}

#[test]
fn runs_a_writer_under_main_holds_behind_a_blocked_body_run_once_it_returns() {
    writer_held_under_main();
}

#[test]
fn runs_a_writer_under_main_holds_behind_a_blocked_body_run_once_it_returns_on_one_worker() {
    writer_held_under_main_on_one_worker();
}

#[test]
fn runs_a_runner_task_under_main_holds_behind_a_blocked_body_run_once_it_returns() {
    runner_held_under_main();
}

#[lithia::test]
async fn a_test_may_return_a_result() -> Result<(), String> {
    let n: SourceHandle<u32> = node!(1);
    lithia::testing::settled(&n).await;
    if *n.get() == 1 { Ok(()) } else { Err(format!("read {}", n.get())) }
}

#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]
async fn a_test_may_start_with_its_clock_paused() {
    let before: std::time::Instant = std::time::Instant::now();
    tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    assert!(before.elapsed() < std::time::Duration::from_secs(60), "the paused clock advanced on its own");
}

#[lithia::test]
async fn spawned_tasks_report_their_output_cancellation_and_panics() {
    let done: lithia::JoinHandle<u32> = lithia::spawn_blocking(|| 7);
    assert_eq!(done.await.expect("the blocking task finishes"), 7);

    let (open, gate): (tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>) =
        tokio::sync::oneshot::channel();
    let gated: lithia::JoinHandle<()> = lithia::spawn(async move {
        let _ = gate.await;
    });
    assert!(!gated.is_finished());
    assert_eq!(format!("{gated:?}"), "JoinHandle { finished: false }");
    open.send(()).unwrap();
    lithia_test::until(|| gated.is_finished()).await;
    assert_eq!(format!("{gated:?}"), "JoinHandle { finished: true }");
    gated.await.expect("the gated task finishes");

    let parked: lithia::JoinHandle<()> = lithia::spawn(std::future::pending::<()>());
    parked.abort();
    let cancelled: lithia::JoinError = parked.await.expect_err("an aborted task gives no output");
    assert!(cancelled.is_cancelled() && !cancelled.is_panic());
    assert_eq!(cancelled.to_string(), "the task was cancelled");
    assert_eq!(format!("{cancelled:?}"), "JoinError { cancelled: true }");
    let back: lithia::JoinError = cancelled.try_into_panic().expect_err("a cancelled task has no panic payload");
    assert!(back.is_cancelled());

    let failing: lithia::JoinHandle<()> = lithia::spawn_blocking(|| panic!("blocking work failed"));
    let panicked: lithia::JoinError = failing.await.expect_err("a panicking task gives no output");
    assert!(panicked.is_panic() && !panicked.is_cancelled());
    assert_eq!(panicked.to_string(), "the task panicked");
    assert_eq!(format!("{panicked:?}"), "JoinError { cancelled: false }");
    let payload: Box<dyn std::any::Any + Send> = panicked.try_into_panic().expect("it panicked");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"blocking work failed"));
}

#[test]
fn values_drop_on_their_own_nodes_runtime() {
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<(bool, Option<tokio::runtime::Id>)>>>;
    /// Notes, when dropped, whether its node was made on runtime A and which runtime it dropped on.
    struct DropsOn(Seen, bool);
    impl Drop for DropsOn {
        fn drop(&mut self) {
            let on: Option<tokio::runtime::Id> =
                tokio::runtime::Handle::try_current().ok().map(|h: tokio::runtime::Handle| h.id());
            self.0.lock().unwrap().push((self.1, on));
        }
    }
    fn watch(runtime: &tokio::runtime::Runtime, on_a: bool, hub: &SourceHandle<u32>, seen: &Seen) {
        let (hub, seen): (SourceHandle<u32>, Seen) = (hub.clone(), seen.clone());
        runtime.block_on(async {
            let init: DropsOn = DropsOn(seen.clone(), on_a);
            node!(
                |hub| {
                    let _ = hub.get();
                    DropsOn(seen.clone(), *on_a)
                },
                { init: init },
            );
        });
    }
    let rt_a: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let rt_b: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let (a_id, b_id): (tokio::runtime::Id, tokio::runtime::Id) = (rt_a.handle().id(), rt_b.handle().id());
    let seen: Seen = Default::default();
    let hub: SourceHandle<u32> = rt_a.block_on(async { node!(0) });
    for i in 0..16 {
        watch(if i % 2 == 0 { &rt_a } else { &rt_b }, i % 2 == 0, &hub, &seen);
    }
    rt_a.block_on(async { lithia::flush().await });
    rt_b.block_on(async { lithia::flush().await });
    rt_a.block_on(async {
        hub.set(1); // every watcher's item replaces its first one
        lithia::flush().await;
    });
    rt_b.block_on(async { lithia::flush().await });
    rt_a.block_on(async {
        drop(hub); // the hub's fall lets go of every watcher, on both runtimes
        let _ = lithia::testing::live_nodes().await;
    });
    let seen: Vec<(bool, Option<tokio::runtime::Id>)> = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3 * 16, "the init value, the first item and the last of each watcher");
    assert!(
        seen.iter().all(|(on_a, on): &(bool, Option<tokio::runtime::Id>)| *on == Some(if *on_a { a_id } else { b_id })),
        "{seen:?}"
    );
}

#[test]
fn plain_sources_drop_their_values_on_their_own_runtime() {
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<Option<tokio::runtime::Id>>>>;
    /// Notes, when dropped, which runtime it dropped on.
    struct DropsOn(Seen);
    impl Drop for DropsOn {
        fn drop(&mut self) {
            let on: Option<tokio::runtime::Id> =
                tokio::runtime::Handle::try_current().ok().map(|h: tokio::runtime::Handle| h.id());
            self.0.lock().unwrap().push(on);
        }
    }
    let rt_a: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let rt_b: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let b_id: tokio::runtime::Id = rt_b.handle().id();
    let seen: Seen = Default::default();
    let source: SourceHandle<DropsOn> = rt_b.block_on(async { node!(DropsOn(seen.clone()), { no_equals }) });
    rt_a.block_on(async {
        source.set(DropsOn(seen.clone())); // the first value drops on the source's runtime, B
        drop(source); // and so does the second
        let _ = lithia::testing::live_nodes().await;
    });
    let seen: Vec<Option<tokio::runtime::Id>> = seen.lock().unwrap().clone();
    assert_eq!(seen, vec![Some(b_id), Some(b_id)]);
}

// `live_nodes` waits for the polls it meets to end, not for a moment in which a loop is not being polled.
#[lithia::test]
async fn live_nodes_are_counted_beside_a_loop_that_is_nearly_always_polled() {
    let base: usize = lithia::testing::live_nodes().await;
    let rounds: SourceHandle<u32> = node!(0);
    let _round: SourceHandle<()> = node!(async {
        loop {
            rounds.update(|n: &u32| n + 1);
            std::thread::sleep(Duration::from_millis(5));
            tokio::task::yield_now().await;
        }
    });
    lithia_test::until(|| *rounds.get() >= 2).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}
