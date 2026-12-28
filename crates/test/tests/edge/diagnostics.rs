// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sites and tracing diagnostics (spec §4.3, §12).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{Changes, DerivedHandle, ErrorReader, Failure, Site, SourceHandle, State, node};
use tracing::Level;

use lithia_test::{Captured, events, find};

fn site_of(error: ErrorReader) -> Option<Site> {
    error.get().as_deref().map(|failure: &Failure| failure.site)
}

#[lithia::test]
async fn a_site_records_where_the_node_was_created() {
    let n: SourceHandle<u32> = node!(1);
    let line: u32 = line!() + 1;
    let failing: DerivedHandle<u32> = node!(|n| {
        if *n.get() > 0 {
            panic!("site probe")
        }
        0
    });
    lithia::flush().await;
    let site: Site = site_of(failing.node.error()).expect("the body panicked");
    assert!(site.file.ends_with("diagnostics.rs"), "{}", site.file);
    assert_eq!(site.line, line);
    assert!(site.module.ends_with("diagnostics"), "{}", site.module);
    assert!(site.function().contains("a_site_records_where_the_node_was_created"), "{}", site.function());
    // Its name and node path are where it stands in its file: the item and the binding.
    assert_eq!(site.name, "ASiteRecordsWhereTheNodeWasCreatedFailing");
    assert_eq!(site.path, format!("{}::a_site_records_where_the_node_was_created@failing", site.module));
    // A release build keeps no body source.
    assert_eq!(site.tokens.contains("site probe"), cfg!(debug_assertions), "{}", site.tokens);
}

#[lithia::test]
async fn the_site_of_a_field_holds_what_was_written_and_nothing_node_adds() {
    let n: SourceHandle<u32> = node!(1);
    let whole = node!(
        short: |n| -> u32 { panic!("{}", *n.get()) } { disposed: MASK },
        explicit: node!(|n| -> u32 { panic!("{}", *n.get()) }, { disposed: MASK }),
        plain: |n| -> u32 { panic!("{}", *n.get()) }
    );
    lithia::flush().await;
    let written = |error: ErrorReader| -> String { site_of(error).expect("the body panicked").tokens.into() };
    let short: String = written(whole.short.node.error());
    let plain: String = written(whole.plain.node.error());
    assert_eq!(short, written(whole.explicit.node.error()));
    for tokens in [&short, &plain] {
        assert!(!tokens.contains("__lithia"), "{tokens}");
        assert_eq!(tokens.contains("panic"), cfg!(debug_assertions), "{tokens}");
    }
    assert_eq!(short.contains("disposed"), cfg!(debug_assertions), "{short}");
}

#[lithia::test]
async fn a_panicking_run_warns_with_its_site_and_message() {
    let _ = events();
    let n: SourceHandle<u32> = node!(0);
    let _boom: DerivedHandle<u32> = node!(|n| if *n.get() == 1 { panic!("warn-probe-7781") } else { 0 });
    lithia::flush().await;
    n.set(1);
    lithia::flush().await;
    let event: Option<Captured> =
        find(Level::WARN, &["run panicked", "warn-probe-7781", "diagnostics.rs"], Duration::from_secs(2)).await;
    assert!(event.is_some());
}

#[lithia::test]
async fn a_node_freed_before_its_first_run_warns() {
    let _ = events();
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let _ = node!(async { 7782u32 });
    lithia::flush().await;
    let event: Option<Captured> =
        find(Level::WARN, &["freed before its first run", &line], Duration::from_secs(2)).await;
    assert!(event.is_some());
}

#[lithia::test]
async fn cuts_warn_for_value_holders_and_debug_for_effects() {
    let _ = events();
    let x: SourceHandle<i32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let clamp: DerivedHandle<bool> = node!(|x| {
        let over: bool = *x.get() > 10;
        if over {
            x.set(10);
        }
        over
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!(*x.get(), 10);
    let event: Option<Captured> =
        find(Level::WARN, &["cut a writer that holds a value", &line], Duration::from_secs(2)).await;
    assert!(event.is_some());
    drop(clamp);

    let y: SourceHandle<i32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let _effect: DerivedHandle<()> = node!(|y| if *y.get() > 10 {
        y.set(10);
    });
    y.set(15);
    lithia::flush().await;
    let event: Option<Captured> = find(Level::DEBUG, &["cut an effect", &line], Duration::from_secs(2)).await;
    assert!(event.is_some());
}

#[lithia::test]
async fn an_unattributed_loop_triggers_the_rerun_rate_warning() {
    let _ = events();
    let n: SourceHandle<u32> = node!(0);
    // A task the body spawns writes with an empty writer set, so nothing attributes this loop.
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let holder: DerivedHandle<()> = node!(|n| {
        let again: SourceHandle<u32> = (*n).clone();
        lithia::spawn(async move { again.update(|v: &u32| v + 1) });
    });
    let _ = tokio::time::timeout(Duration::from_millis(100), lithia::flush()).await;
    let event: Option<Captured> =
        find(Level::WARN, &["reran faster than the configured rate", &line], Duration::from_secs(5)).await;
    lithia::dispose(&holder);
    assert!(event.is_some(), "loop count {}", *n.get());
}

/// A `batches: WHOLE` join whose input never pauses runs on the ready propagation windows once 64 of them have
/// become ready while it waited, and warns once.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_whole_batches_join_runs_once_input_has_kept_it_waiting_too_long() {
    let _ = events();
    let a: SourceHandle<u32> = node!(0);
    let b: SourceHandle<u32> = node!(0);
    // `slow` holds `b`'s propagation window at the gate, so the join keeps waiting for it.
    let (open, gate): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let gate: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(gate));
    let slow: DerivedHandle<u32> = node!(|b| {
        let value: u32 = *b.get();
        if value > 0 {
            // Blocking hands the worker's queue on, or a run tokio queued behind this one waits too.
            tokio::task::block_in_place(|| {
                let _ = gate.lock().unwrap().recv();
            });
        }
        value * 10
    });
    let runs: Arc<std::sync::atomic::AtomicU32> = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let join: DerivedHandle<u32> = node!(
        |a, slow| {
            runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *a.get() + *slow.get()
        },
        { batches: WHOLE },
    );
    lithia::flush().await;
    let before: u32 = runs.load(std::sync::atomic::Ordering::SeqCst);
    b.set(1);
    tokio::task::yield_now().await;
    // Each write is a propagation window of its own that becomes ready at the join while `b`'s waits.
    for value in 1..64u32 {
        a.set(value);
        tokio::task::yield_now().await;
    }
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), before, "ran before the bound");
    a.set(64);
    tokio::task::yield_now().await;
    let deadline: tokio::time::Instant = tokio::time::Instant::now() + Duration::from_secs(5);
    // The body counts its run before the run publishes, so wait for the value itself.
    while *join.get() == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(*join.get(), 64, "ran on the ready propagation windows, without `b`'s");
    let event: Option<Captured> = find(Level::WARN, &["batches: WHOLE", &line], Duration::from_secs(2)).await;
    assert!(event.is_some());
    open.send(()).unwrap();
    lithia::flush().await;
    assert_eq!(*join.get(), 74);
}

const UNREAD: &str = "nothing reads it";

#[lithia::test]
async fn a_memo_that_loses_its_last_child_warns_that_nothing_reads_it() {
    let _ = events();
    let input: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let memo: DerivedHandle<u32> = node!(|input| *input.get() + 1);
    let reader: DerivedHandle<()> = node!(|memo| {
        let _ = memo.get();
    });
    lithia::flush().await;
    // Support keeps the memo for its reader: no warning.
    drop(memo);
    lithia::flush().await;
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_millis(50)).await.is_none());
    // Its last reader goes without a fall reaching the memo.
    lithia::dispose(&reader);
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_secs(2)).await.is_some());
    drop(input);
}

#[lithia::test]
async fn a_memo_that_loses_its_last_stream_warns_that_nothing_reads_it() {
    let _ = events();
    let input: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let memo: DerivedHandle<u32> = node!(|input| *input.get() + 1);
    let stream: Changes<u32> = memo.changes();
    lithia::flush().await;
    drop(memo);
    lithia::flush().await;
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_millis(50)).await.is_none());
    drop(stream);
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_secs(2)).await.is_some());
    drop(input);
}

#[lithia::test]
async fn a_memo_that_loses_its_last_child_by_edge_alone_warns_too() {
    let _ = events();
    let input: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let memo: DerivedHandle<u32> = node!(|input| *input.get() + 1);
    // Its body never reads the memo, so only the edge makes it a reader.
    let child: DerivedHandle<()> = node!(|memo| {});
    lithia::flush().await;
    drop(memo);
    lithia::flush().await;
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_millis(50)).await.is_none());
    lithia::dispose(&child);
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_secs(2)).await.is_some());
    drop(input);
}

/// Panics on every event, as a broken subscriber would.
struct PanickingLayer;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for PanickingLayer {
    fn on_event(&self, _event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        panic!("subscriber panics");
    }
}

#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_panicking_subscriber_leaves_lithia_working() {
    use tracing_subscriber::layer::SubscriberExt;
    let subscriber: tracing_subscriber::layer::Layered<PanickingLayer, tracing_subscriber::Registry> =
        tracing_subscriber::registry().with(PanickingLayer);
    let _default: tracing::subscriber::DefaultGuard = tracing::subscriber::set_default(subscriber);
    let n: SourceHandle<u32> = node!(0);
    let checked: DerivedHandle<u32> = node!(|n| {
        let value: u32 = *n.get();
        assert_ne!(value, 1, "the body refuses 1");
        value
    });
    lithia::flush().await;
    n.set(1); // the run panics, and so does the subscriber its warning reaches
    let flushed: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(2), lithia::flush()).await;
    assert!(flushed.is_ok(), "flush hung after the subscriber panicked");
    assert!(checked.node.state().get() == State::Failed);
    n.set(2);
    lithia::flush().await;
    assert_eq!(*checked.get(), 2);
}

/// Panics when dropped, as state holding a broken resource might.
struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("drop-probe-7783");
    }
}

#[lithia::test]
async fn a_comparator_whose_drop_panics_is_reported_not_raised() {
    let _ = events();
    let input: SourceHandle<u32> = node!(1);
    let state: PanicsOnDrop = PanicsOnDrop;
    let node: DerivedHandle<u32> = node!(
        |input| *input.get(),
        {
            equals: move |a: &u32, b: &u32| {
                let _held: &PanicsOnDrop = &state;
                a == b
            },
        },
    );
    lithia::flush().await;
    lithia::dispose(&node);
    drop(node);
    input.set(2);
    let flushed: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(2), lithia::flush()).await;
    assert!(flushed.is_ok());
    let event: Option<Captured> =
        find(Level::WARN, &["a dropped value panicked", "drop-probe-7783"], Duration::from_secs(2)).await;
    assert!(event.is_some(), "the panic is reported where the value drops");
}

#[lithia::test]
async fn failures_and_sites_format_their_parts() {
    let root: SourceHandle<u32> = node!(0);
    let line: u32 = line!() + 1;
    let failing: DerivedHandle<u32> = node!(|root| if *root.get() == 0 { panic!("format-probe-7784") } else { 0 });
    let through: DerivedHandle<u32> = node!(|failing| *failing.get(), { resilience: NONE });
    lithia::flush().await;
    let Some(own) = (*failing.node.error().get()).clone() else { panic!("the body panicked") };
    assert_eq!(own.to_string(), format!("{} ({})", own.message, own.site));
    assert!(
        own.to_string().contains("format-probe-7784") && own.to_string().contains(&format!("diagnostics.rs:{line}:"))
    );
    let site: String = format!("{:?}", own.site);
    assert!(site.starts_with("Site { file: \"") && site.contains(&format!("line: {line}, column: ")), "{site}");
    assert!(site.contains("module: \"") && site.contains("failures_and_sites_format_their_parts"), "{site}");
    assert!(site.contains("name: \"FailuresAndSitesFormatTheirPartsFailing\", path: \""), "{site}");
    assert!(std::error::Error::source(&*own).is_none(), "its own panic has no cause");
    let Some(caused) = (*through.node.error().get()).clone() else { panic!("the child failed through its parent") };
    let source: &dyn std::error::Error = std::error::Error::source(&*caused).expect("the parent's failure");
    assert_eq!(source.to_string(), own.to_string());
}

#[lithia::test]
async fn parent_failures_and_ghost_reads_report_at_debug() {
    let _ = events();
    let root: SourceHandle<u32> = node!(0);
    let failing: DerivedHandle<u32> = node!(|root| if *root.get() == 0 { panic!("parent-probe-7785") } else { 0 });
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let through: DerivedHandle<u32> = node!(|failing| *failing.get(), { resilience: NONE });
    lithia::flush().await;
    assert!(through.node.state().get() == State::Failed);
    let event: Option<Captured> =
        find(Level::DEBUG, &["node failed through its parents", "parent-probe-7785", &line], Duration::from_secs(2))
            .await;
    assert!(event.is_some());

    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let masked: SourceHandle<u32> = node!(7, { disposed: MASK });
    lithia::dispose(&masked);
    assert_eq!(*masked.get(), 7);
    let event: Option<Captured> =
        find(Level::DEBUG, &["read of a disposed node", "disposed=", &line], Duration::from_secs(2)).await;
    assert!(event.is_some());
}

#[lithia::test]
async fn superseded_runs_and_falls_of_support_report_at_trace() {
    let _ = events();
    let input: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let slow: DerivedHandle<u32> = node!(async |input| {
        let value: u32 = *input.get();
        tokio::time::sleep(Duration::from_millis(if value == 1 { 500 } else { 0 })).await;
        value
    });
    lithia::flush().await;
    input.set(1);
    lithia::flush().await;
    input.set(2); // supersedes the run still sleeping on 1
    lithia::testing::settled(&slow).await;
    assert_eq!(*slow.get(), 2);
    let event: Captured = find(Level::TRACE, &["run superseded or aborted", &line], Duration::from_secs(2))
        .await
        .expect("the superseded run is traced");
    let run: &str = event.text.split("run=").nth(1).unwrap_or_default();
    assert!(run.starts_with(|c: char| c.is_ascii_digit()), "the run counter: {}", event.text);

    const WATCHERS: usize = 23;
    let hub: SourceHandle<u32> = node!(0);
    for _ in 0..WATCHERS {
        node!(|hub| {
            let _ = hub.get();
        });
    }
    lithia::flush().await;
    let before: usize = events().lock().unwrap().len();
    drop(hub); // the last anchor goes: the hub's support falls, and each watcher's with it
    let _ = lithia::testing::live_nodes().await;
    let falls: Vec<usize> = events().lock().unwrap()[before..]
        .iter()
        .filter(|event: &&Captured| event.level == Level::TRACE && event.text.contains("lithia: falls"))
        .filter_map(|event: &Captured| event.text.split("falls=").nth(1)?.split(' ').next()?.parse().ok())
        .collect();
    assert!(falls.iter().any(|count: &usize| *count > WATCHERS), "falls reported: {falls:?}");
}

/// The rerun-rate threshold the tests run with, from `.cargo/config.toml`; `None` if another one is set.
fn test_rerun_rate() -> Option<u32> {
    std::env::var("LITHIA_RERUN_RATE").ok().filter(|rate: &String| rate == "1000").map(|_| 1000)
}

/// Rerun-rate warnings naming `line` of this file so far.
fn rate_warnings(line: &str) -> usize {
    events()
        .lock()
        .unwrap()
        .iter()
        .filter(|event: &&Captured| {
            event.level == Level::WARN && event.text.contains("reran faster") && event.text.contains(line)
        })
        .count()
}

#[lithia::test]
async fn the_rerun_rate_warns_once_a_window_passes_the_threshold() {
    let _ = events();
    let Some(threshold) = test_rerun_rate() else { return };
    let started: std::time::Instant = std::time::Instant::now();
    let n: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let watcher: DerivedHandle<u32> = node!(|n| *n.get());
    lithia::flush().await; // run 1
    for value in 1..threshold {
        n.set(value);
        lithia::flush().await;
    }
    let at_threshold: usize = rate_warnings(&line);
    n.set(threshold);
    lithia::flush().await; // run threshold + 1
    for value in threshold + 1..threshold + 10 {
        n.set(value);
        lithia::flush().await;
    }
    if started.elapsed() > Duration::from_millis(900) {
        eprintln!("too slow to stay within one window; skipped");
        return;
    }
    assert_eq!(at_threshold, 0, "no warning at the threshold itself");
    assert!(find(Level::WARN, &["reran faster", &line], Duration::from_secs(1)).await.is_some());
    assert_eq!(rate_warnings(&line), 1, "once per window");
    assert_eq!(*watcher.get(), threshold + 9);
}

#[lithia::test]
async fn the_rerun_rate_counts_runs_within_one_second() {
    let _ = events();
    let Some(threshold) = test_rerun_rate() else { return };
    let n: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let _watcher: DerivedHandle<u32> = node!(|n| *n.get());
    lithia::flush().await;
    for value in 1..threshold * 6 / 10 {
        n.set(value);
        lithia::flush().await;
    }
    tokio::time::sleep(Duration::from_millis(1100)).await;
    for value in 0..threshold / 2 {
        n.set(value);
        lithia::flush().await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(rate_warnings(&line), 0, "the runs spread over two windows");
}

#[lithia::test]
async fn the_rerun_rate_threshold_comes_from_the_environment() {
    let _ = events();
    if test_rerun_rate().is_none() {
        return;
    }
    let n: SourceHandle<u32> = node!(0);
    // A few thousand runs a second: over the tests' threshold, far under the default.
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let holder: DerivedHandle<()> = node!(|n| {
        let again: SourceHandle<u32> = (*n).clone();
        lithia::spawn(async move {
            let until: std::time::Instant = std::time::Instant::now() + Duration::from_micros(250);
            while std::time::Instant::now() < until {
                std::hint::spin_loop();
            }
            again.update(|v: &u32| v + 1);
        });
    });
    let event: Option<Captured> = find(Level::WARN, &["reran faster", &line], Duration::from_secs(5)).await;
    lithia::dispose(&holder);
    assert!(event.is_some(), "loop count {}", *n.get());
}

#[lithia::test]
async fn a_memo_whose_last_reader_was_a_finished_block_warns_that_nothing_reads_it() {
    let _ = events();
    let input: SourceHandle<u32> = node!(0);
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let memo: DerivedHandle<u32> = node!(|input| *input.get() + 1);
    let held: DerivedHandle<u32> = memo.clone();
    drop(memo);
    let (done, finished): (tokio::sync::oneshot::Sender<u32>, tokio::sync::oneshot::Receiver<u32>) =
        tokio::sync::oneshot::channel();
    // A one-shot block takes the memo's last handle; once it ends, nothing reads the memo.
    let block: SourceHandle<()> = node!(async move {
        let _ = done.send(*held.get());
    });
    let _ = finished.await.unwrap();
    lithia::testing::settled(&block).await;
    assert!(find(Level::WARN, &[UNREAD, &line], Duration::from_secs(2)).await.is_some());
    drop((block, input));
}

#[lithia::test]
async fn a_block_polled_twice_or_emitting_was_under_way_and_never_warns_when_freed() {
    let _ = events();
    let line: String = format!("diagnostics.rs:{}", line!() + 1);
    let twice: SourceHandle<u32> = node!(async {
        tokio::time::sleep(Duration::from_millis(2)).await;
        tokio::time::sleep(Duration::from_millis(2)).await;
        std::future::pending::<u32>().await
    });
    let emit_line: String = format!("diagnostics.rs:{}", line!() + 1);
    let emitting = node!((out) async {
        emit { out: 1u32 };
        std::future::pending::<()>().await;
    });
    lithia_test::until(|| *emitting.out.get() == 1).await;
    tokio::time::sleep(Duration::from_millis(40)).await;
    drop((twice, emitting));
    let _ = lithia::testing::live_nodes().await;
    assert!(find(Level::WARN, &["freed before its first run", &line], Duration::from_millis(100)).await.is_none());
    assert!(find(Level::WARN, &["freed before its first run", &emit_line], Duration::from_millis(50)).await.is_none());
}

/// A cut decided as a node is seeded, here a loop through creation, names the seeded node as the one
/// written (spec §7.4, §12).
#[lithia::test]
async fn a_cut_at_a_seed_names_the_node_written() {
    events(); // collects from here on
    let n: SourceHandle<u32> = node!(0);
    let _holder: DerivedHandle<Option<DerivedHandle<()>>> = node!(|n| { Some(node!(|n| n.update(|v: &u32| v + 1))) });
    lithia::flush().await;
    assert_eq!(*n.get(), 1);
    let here: &str = "a_cut_at_a_seed_names_the_node_written";
    let first: Option<Captured> = find(Level::DEBUG, &["a cycle cut an effect", here], Duration::from_secs(5)).await;
    assert!(first.is_some(), "the loop is cut");
    let cuts: Vec<Captured> = events()
        .lock()
        .unwrap()
        .iter()
        .filter(|event: &&Captured| event.text.contains("a cycle cut") && event.text.contains(here))
        .cloned()
        .collect();
    assert!(cuts.iter().all(|cut: &Captured| !cut.text.contains("<unknown>")), "{cuts:?}");
}

/// A run that makes two nodes with equal keys at one site is warned, and one that makes them with distinct keys is not
/// (spec §10.1, Keyed nodes).
#[lithia::test]
async fn a_run_that_makes_two_nodes_with_one_key_at_one_site_is_warned_once() {
    let _ = events();
    let trigger: SourceHandle<u32> = node!(0);
    let same_line: String = format!("diagnostics.rs:{}", line!() + 3);
    let _same: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|trigger| {
        let t: u32 = *trigger.get();
        (0..2).map(|_: u32| node!(t, { key: 0u8 })).collect::<Vec<SourceHandle<u32>>>()
    });
    let apart_line: String = format!("diagnostics.rs:{}", line!() + 3);
    let _apart: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|trigger| {
        let t: u32 = *trigger.get();
        (0..2u8).map(|key: u8| node!(t, { key: key })).collect::<Vec<SourceHandle<u32>>>()
    });
    lithia::flush().await;
    let text: &str = "created two nodes with the same key";
    assert!(find(Level::WARN, &[text, &same_line], Duration::from_secs(2)).await.is_some());
    let reports: usize = events()
        .lock()
        .unwrap()
        .iter()
        .filter(|event: &&Captured| event.text.contains(text) && event.text.contains(&same_line))
        .count();
    assert_eq!(reports, 1, "a duplicate is reported once, not by the lookup and again as it joins its creator");
    // A rerun reclaims both, and reports the second as a duplicate as well.
    trigger.set(1);
    lithia::flush().await;
    let reports: usize = events()
        .lock()
        .unwrap()
        .iter()
        .filter(|event: &&Captured| event.text.contains(text) && event.text.contains(&same_line))
        .count();
    assert_eq!(reports, 2);
    assert!(find(Level::WARN, &[text, &apart_line], Duration::from_millis(100)).await.is_none());
}
