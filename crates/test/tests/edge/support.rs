// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support, captures and letting go at their edges (spec §4.2, §10.1, §12).

#![allow(clippy::type_complexity, clippy::get_first)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, Readable, Setter, SourceHandle, node};
use tokio::sync::oneshot;
use tracing::Level;

use lithia_test::{events, until};

/// Whether a warning containing `text` and naming `line` of this file arrives within `limit`.
async fn warned(text: &str, line: u32, limit: Duration) -> bool {
    lithia_test::warned("support.rs", text, line, limit).await
}

fn bump(n: &u32) -> u32 {
    n + 1
}

/// Whether a handle-less watcher on `t` outlives `t`'s handle beside the node `make` starts on `k`
/// capturing `t`: exactly when that node may write `t`.
async fn keeps_watcher(make: impl FnOnce(&SourceHandle<u32>, &SourceHandle<u32>)) -> bool {
    let k: SourceHandle<u32> = node!(0);
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let t: SourceHandle<u32> = node!(1);
    node!(|t| seen.set(*t.get()));
    make(&k, &t);
    lithia::flush().await;
    drop(t);
    let live: usize = lithia::testing::live_nodes().await;
    assert!(live == base + 2 || live == base + 3, "live {live}, base {base}");
    lithia::dispose(&k);
    live == base + 3
}

fn pass_along(n: &SourceHandle<u32>) {
    let _ = n.get();
}

macro_rules! touch {
    ($n:ident) => {
        let _ = $n.get();
    };
}

#[lithia::test]
async fn reads_make_no_edge_and_other_uses_do() {
    assert!(
        !keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, t): (SourceHandle<u32>, SourceHandle<u32>) = (k.clone(), t.clone());
            node!(|k| {
                let _ = (k.get(), t.get(), t.try_get(), t.accessor(), t.node.state(), t.node.error().get());
                println!("{t:?} {:?}", t.get());
            });
        })
        .await,
        "reads"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, t): (SourceHandle<u32>, SourceHandle<u32>) = (k.clone(), t.clone());
            node!(|k| {
                let _ = k.get();
                pass_along(t); // a function may write it
            });
        })
        .await,
        "passed to a function"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, t): (SourceHandle<u32>, SourceHandle<u32>) = (k.clone(), t.clone());
            node!(|k| {
                let _ = k.get();
                touch!(t); // a user macro may write it
            });
        })
        .await,
        "a user macro"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, t): (SourceHandle<u32>, SourceHandle<u32>) = (k.clone(), t.clone());
            node!(|k| println!("{:?} {:?}", k.get(), t.set(1)));
        })
        .await,
        "a write inside a formatting argument"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, items): (SourceHandle<u32>, Vec<SourceHandle<u32>>) = (k.clone(), vec![t.clone()]);
            node!(|k| {
                let _ = k.get();
                let _ = items.get(0).map(|item: &SourceHandle<u32>| *item.get()); // not a handle's `get`
            });
        })
        .await,
        "`items.get(0)` on a captured `Vec`"
    );
}

/// A generic helper: `n` is not a dependency, so its capture may write.
fn generic_reader<R: Readable<Value = u32> + Clone + Send + Sync + 'static>(k: &SourceHandle<u32>, n: &R) {
    let (k, n): (SourceHandle<u32>, R) = (k.clone(), n.clone());
    node!(|k| {
        let _ = (k.get(), n.get());
    });
}

/// A generic dependency only read is a read-only capture.
fn generic_dependency<R: Readable<Value = u32> + Clone + Send + Sync + 'static>(k: &SourceHandle<u32>, n: &R) {
    let (k, n): (SourceHandle<u32>, R) = (k.clone(), n.clone());
    node!(|k, n| {
        let _ = (k.get(), n.get());
    });
}

#[derive(Clone)]
struct Pair {
    t: SourceHandle<u32>,
    label: String,
}

#[lithia::test]
async fn generic_code_self_and_field_paths() {
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| generic_reader(k, t)).await,
        "generic non-dependency"
    );
    assert!(
        !keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| generic_dependency(k, t)).await,
        "generic dependency"
    );
    assert!(
        !keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, pair): (SourceHandle<u32>, Pair) = (k.clone(), Pair { t: t.clone(), label: "p".to_string() });
            node!(|k| {
                let _ = (k.get(), pair.t.get());
            });
        })
        .await,
        "a field path only read"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, pair): (SourceHandle<u32>, Pair) = (k.clone(), Pair { t: t.clone(), label: "p".to_string() });
            node!(|k| {
                let _ = (k.get(), pair.t.get(), pair.label.len()); // `label` is not a handle
            });
        })
        .await,
        "a field path that is not a handle"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, pair): (SourceHandle<u32>, Pair) = (k.clone(), Pair { t: t.clone(), label: "p".to_string() });
            node!(|k| {
                let _ = k.get();
                let held: &Pair = pair; // a use of the name itself
                let _ = held.t.get();
            });
        })
        .await,
        "the name used whole"
    );
}

#[lithia::test]
async fn move_bodies_classify_field_paths_too() {
    assert!(
        !keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, pair): (SourceHandle<u32>, Pair) = (k.clone(), Pair { t: t.clone(), label: "p".to_string() });
            node!(move |k| {
                let _ = (k.get(), pair.t.get());
            });
        })
        .await,
        "a field path only read"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, pair): (SourceHandle<u32>, Pair) = (k.clone(), Pair { t: t.clone(), label: "p".to_string() });
            node!(move |k| {
                let _ = k.get();
                pair.t.set(1);
            });
        })
        .await,
        "a field path written"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, pair): (SourceHandle<u32>, Pair) = (k.clone(), Pair { t: t.clone(), label: "p".to_string() });
            node!(move |k| {
                let _ = (k.get(), pair.t.get(), pair.label.len()); // `label` is not a handle
            });
        })
        .await,
        "a field path that is not a handle"
    );
}

struct Guard(Arc<AtomicBool>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct AppState {
    hits: AtomicU32,
    _guard: Guard,
}

#[lithia::test]
async fn a_field_through_an_arc_compiles_and_its_guard_lives_with_the_effect() {
    let dropped: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let state: Arc<AppState> = Arc::new(AppState { hits: AtomicU32::new(0), _guard: Guard(dropped.clone()) });
    let k: SourceHandle<u32> = node!(0);
    let counter: DerivedHandle<()> = node!(|k| {
        let _ = k.get();
        state.hits.fetch_add(1, Ordering::SeqCst);
    });
    let probe: Arc<AppState> = state.clone();
    drop(state);
    lithia::flush().await;
    k.set(1);
    lithia::flush().await;
    assert_eq!(probe.hits.load(Ordering::SeqCst), 2);
    drop(probe);
    assert!(!dropped.load(Ordering::SeqCst), "the effect's capture keeps the guard");
    lithia::dispose(&counter);
    until(|| dropped.load(Ordering::SeqCst)).await;
}

#[lithia::test]
async fn handles_cloned_out_of_a_body_are_outside_handles() {
    let k: SourceHandle<u32> = node!(0);
    let seen: SourceHandle<u32> = node!(0);
    let slot: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::new(Mutex::new(None));
    let base: usize = lithia::testing::live_nodes().await;
    let t: SourceHandle<u32> = node!(4);
    node!(|t| seen.set(*t.get()));
    let copier: DerivedHandle<()> = node!(|k| {
        let _ = k.get();
        *slot.lock().unwrap() = Some(t.clone());
    });
    lithia::flush().await;
    drop(t);
    lithia::dispose(&copier);
    // The copy in the slot anchors `t`, so its watcher lives on after the copier is gone.
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    slot.lock().unwrap().take();
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn a_handle_moved_out_of_an_async_move_block_counts_once_the_block_ends() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(t);
    });
    let moved: SourceHandle<u32> = rx.await.unwrap(); // out of the block, which has ended
    let watcher: DerivedHandle<()> = node!(|moved| seen.set(*moved.get()));
    lithia::flush().await;
    assert_eq!(*seen.get(), 3);
    drop(block);
    drop(watcher); // `moved` anchors `t` now, so support keeps the watcher
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    moved.set(4);
    lithia::flush().await;
    assert_eq!(*seen.get(), 4);
    drop(moved);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn a_handle_moved_out_of_a_finished_move_block_anchors_its_node() {
    let seen: SourceHandle<u32> = node!(0);
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(t);
    });
    let back: SourceHandle<u32> = rx.await.unwrap();
    lithia::testing::settled(&block).await;
    node!(|back| seen.set(*back.get()));
    // Without the block that may write it, `back` alone holds the node, and the clone's end leaves it that.
    drop(block);
    lithia::flush().await;
    drop(back.clone());
    back.set(5);
    lithia::flush().await;
    assert_eq!(*seen.get(), 5);
}

// One thread, so the block's run task cannot end the lease before disposal does.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_handle_moved_out_of_a_disposed_move_block_counts_at_once() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(t);
        std::future::pending::<()>().await;
    });
    let moved: SourceHandle<u32> = rx.await.unwrap(); // out of the block, which still runs
    node!(|moved| seen.set(*moved.get()));
    lithia::flush().await;
    // Disposal ends the block's lease before support is recomputed, so `moved` anchors `t` in time.
    lithia::dispose(&block);
    moved.set(5);
    lithia::flush().await;
    assert_eq!(*seen.get(), 5);
    drop(block);
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    drop(moved);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

// One thread, so the block's run task cannot stop, and end the lease itself, before the node is disposed.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_handle_moved_out_of_a_move_block_a_write_replaced_counts_before_its_run_stops() {
    let seen: SourceHandle<u32> = node!(0);
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let block: SourceHandle<u32> = node!(async move {
        let _ = tx.send(t);
        std::future::pending::<u32>().await
    });
    let moved: SourceHandle<u32> = rx.await.unwrap(); // out of the block, which still runs
    node!(|moved| seen.set(*moved.get()));
    lithia::flush().await;
    // The write takes the block's place, so disposal finds none: the write has ended its lease.
    block.set(1);
    lithia::dispose(&block);
    moved.set(5);
    lithia::flush().await;
    assert_eq!(*seen.get(), 5);
}

#[lithia::test]
async fn a_block_holds_what_it_may_write_until_a_writer_it_made_does() {
    let base: usize = lithia::testing::live_nodes().await;
    let go: SourceHandle<u32> = node!(2);
    let x: SourceHandle<u32> = node!(0);
    let seen: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let e: DerivedHandle<()> = node!(|x| seen.store(*x.get(), Ordering::SeqCst));
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let parent: SourceHandle<u32> = go.clone();
    // Holds `x` inside its body; once told to, it creates a writer of `x` on `go`, and ends.
    let block: SourceHandle<()> = node!(async move {
        let _ = rx.await;
        node!(|parent| x.set(*parent.get() * 10));
    });
    lithia::flush().await;
    drop((e, block)); // nobody holds them, and the block may still write `x`
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    tx.send(()).unwrap();
    until(|| seen.load(Ordering::SeqCst) == 20).await; // the block's run goes on outside any flush
    lithia::testing::settled(&go).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 4, "its writer, on the held `go`, in place of the block");
    go.set(3);
    lithia::flush().await;
    assert_eq!(seen.load(Ordering::SeqCst), 30);
    drop(go);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// `x`, `d` that reads it and `w` that reads `d` and may write `x`: each holds the next.
fn write_cycle(
    x: SourceHandle<u32>,
    runs: &Arc<AtomicU32>,
) -> (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) {
    let runs: Arc<AtomicU32> = runs.clone();
    let d: DerivedHandle<u32> = node!(|x| {
        runs.fetch_add(1, Ordering::SeqCst);
        *x.get() + 1
    });
    let w: DerivedHandle<()> = node!(|d| {
        if *d.get() > 5 {
            x.set(0);
        }
    });
    (x, d, w)
}

#[lithia::test]
async fn a_write_cycle_lives_on_after_its_last_handle() {
    let base: usize = lithia::testing::live_nodes().await;
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let (x, d, w): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) = write_cycle(node!(0), &runs);
    let trigger: SourceHandle<u32> = node!(0);
    node!(|trigger| x.set(*trigger.get()));
    lithia::flush().await;
    drop((x, d, w));
    assert_eq!(lithia::testing::live_nodes().await, base + 5);
    let before: u32 = runs.load(Ordering::SeqCst);
    trigger.set(9);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), before + 2, "on 9, and on the 0 written back");
    drop(trigger);
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "the cycle holds itself");
}

#[lithia::test]
async fn a_write_cycle_ends_with_one_of_its_nodes_disposed_or_its_source_scoped() {
    let base: usize = lithia::testing::live_nodes().await;
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let ends: [fn(&SourceHandle<u32>, &DerivedHandle<u32>, &DerivedHandle<()>); 3] =
        [|x, _, _| lithia::dispose(x), |_, d, _| lithia::dispose(d), |_, _, w| lithia::dispose(w)];
    for (disposed, end) in ends.into_iter().enumerate() {
        let (x, d, w): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) = write_cycle(node!(0), &runs);
        lithia::flush().await;
        end(&x, &d, &w);
        drop((x, d, w));
        assert_eq!(lithia::testing::live_nodes().await, base, "node {disposed} disposed");
    }
    let cycle: (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) = write_cycle(node!(0).scoped(), &runs);
    lithia::flush().await;
    drop(cycle);
    assert_eq!(lithia::testing::live_nodes().await, base, "its source is scoped");
}

#[lithia::test]
async fn a_write_cycle_a_rerun_replaces_ends_unless_something_outside_reads_it() {
    // The first run's cycle, with its reader outside, is the only one a rerun leaves.
    for (read_outside, left) in [(false, 0), (true, 4)] {
        let base: usize = lithia::testing::live_nodes().await;
        let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
        let page: SourceHandle<u32> = node!(0);
        let writer: Arc<Mutex<Option<DerivedHandle<()>>>> = Arc::new(Mutex::new(None));
        let (made_runs, made): (Arc<AtomicU32>, Arc<Mutex<Option<DerivedHandle<()>>>>) = (runs.clone(), writer.clone());
        let maker: DerivedHandle<()> = node!(|page| {
            let _ = page.get();
            let (_, _, w): (SourceHandle<u32>, DerivedHandle<u32>, DerivedHandle<()>) =
                write_cycle(node!(0), made_runs);
            if *read_outside {
                made.lock().unwrap().get_or_insert(w);
            }
        });
        lithia::flush().await;
        if let Some(w) = writer.lock().unwrap().as_ref() {
            node!(|w| {
                w.get();
            });
        }
        for turned in 1..=2 {
            page.set(turned);
            lithia::flush().await;
        }
        let (held, cycle): (usize, usize) = (2, 3);
        assert_eq!(lithia::testing::live_nodes().await, base + held + cycle + left, "read outside: {read_outside}");
        // Its maker gone, the last run's cycle is one like any other (spec §10.1).
        drop((maker, page, writer));
        assert_eq!(lithia::testing::live_nodes().await, base + cycle + left, "read outside: {read_outside}");
    }
}

#[lithia::test]
async fn scoped_on_a_node_support_let_go_of() {
    let base: usize = lithia::testing::live_nodes().await;
    let x: SourceHandle<u32> = node!(1);
    let m: DerivedHandle<u32> = node!(|x| *x.get() * 2);
    let (tx, rx): (oneshot::Sender<DerivedHandle<u32>>, oneshot::Receiver<DerivedHandle<u32>>) = oneshot::channel();
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(m);
    });
    let m: DerivedHandle<u32> = rx.await.unwrap(); // internal, so `m` anchors nothing
    drop(block);
    lithia::flush().await;
    drop(x); // support lets go of `m`; the internal handle still holds it
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    let m: DerivedHandle<u32> = m.scoped();
    assert_eq!(*m.get(), 2);
    drop(m);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn a_let_go_inside_an_update_closure() {
    let x: SourceHandle<u32> = node!(0);
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let t: SourceHandle<u32> = node!(1);
    let watch_x: DerivedHandle<()> = node!(|x| {
        let _ = x.get();
    });
    node!(|t| seen.set(*t.get()));
    lithia::flush().await;
    let held: Mutex<Option<(SourceHandle<u32>, DerivedHandle<()>)>> = Mutex::new(Some((t, watch_x)));
    x.update(|v: &u32| {
        drop(held.lock().unwrap().take()); // last handles drop with `x`'s write lock held
        v + 1
    });
    lithia::flush().await;
    assert_eq!((*x.get(), lithia::testing::live_nodes().await), (1, base + 1)); // only `watch_x` lives, on `x`
}

/// The node that `lithia::spawn_blocking` makes once the run that began it is gone runs, and stays while its parent does.
#[lithia::test]
async fn a_node_blocking_work_makes_after_its_maker_was_freed_is_one_like_any_other() {
    let (go_tx, go_rx): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let go_rx: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(go_rx));
    let sum: Arc<AtomicU32> = Arc::default();
    let other: SourceHandle<u32> = node!(1);
    {
        let k: SourceHandle<u32> = node!(0);
        node!(|k| {
            let _ = k.get();
            let (go_rx, sum, other): (Arc<Mutex<std::sync::mpsc::Receiver<()>>>, Arc<AtomicU32>, SourceHandle<u32>) =
                (go_rx.clone(), sum.clone(), other.clone());
            lithia::spawn_blocking(move || {
                let _ = go_rx.lock().unwrap().recv();
                node!(|other| {
                    sum.fetch_add(*other.get(), Ordering::SeqCst);
                });
            });
        });
        lithia::flush().await;
    } // `k` goes, and the effect with it, while its blocking work waits
    go_tx.send(()).unwrap();
    until(|| sum.load(Ordering::SeqCst) == 1).await;
    other.set(10);
    until(|| sum.load(Ordering::SeqCst) == 11).await;
}

#[lithia::test]
async fn the_growth_warning_names_the_site() {
    let _ = events();
    let k: SourceHandle<u32> = node!(0);
    let line: u32 = line!() + 2;
    for _ in 0..1_000 {
        node!(|k| {
            let _ = k.get();
        });
    }
    assert!(warned("keep piling up", line, Duration::from_secs(2)).await);
    lithia::dispose(&k);
}

#[lithia::test]
async fn live_nodes_drains_the_drops_it_raised() {
    let rows: SourceHandle<Vec<DerivedHandle<()>>> = node!(Vec::new());
    let n: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    rows.set(
        (0..20)
            .map(|_| {
                let n: SourceHandle<u32> = n.clone();
                node!(|n| {
                    let _ = n.get();
                })
                .scoped()
            })
            .collect(),
    );
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 20);
    rows.set(Vec::new()); // the old value drops, and its nodes with it
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_last_handle_drop_races_a_creation_on_the_same_node() {
    let base: usize = lithia::testing::live_nodes().await;
    let seen: SourceHandle<u32> = node!(0);
    for _ in 0..200 {
        let n: SourceHandle<u32> = node!(1);
        let other: SourceHandle<u32> = n.clone();
        let seen_there: SourceHandle<u32> = seen.clone();
        let runtime: tokio::runtime::Handle = tokio::runtime::Handle::current();
        let creator: std::thread::JoinHandle<()> = std::thread::spawn(move || {
            let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
            let made: DerivedHandle<()> = node!(|other| seen_there.update(bump));
            drop(other);
            drop(made);
        });
        drop(n);
        creator.join().unwrap();
    }
    lithia::flush().await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 1); // only `seen`
}

#[lithia::test]
async fn a_setter_anchors_what_its_node_feeds_until_it_drops() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let t: SourceHandle<u32> = node!(1);
    node!(|t| seen.set(*t.get()));
    let writer: Setter<u32> = t.setter();
    let debug: String = format!("{writer:?}");
    assert!(debug.starts_with("Setter { id: ") && debug.contains("support.rs:"), "{debug}");
    drop(t);
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "the setter can still change `t`");
    writer.set(5);
    lithia::flush().await;
    assert_eq!(*seen.get(), 5);
    let copy: Setter<u32> = writer.clone();
    drop(writer);
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "its clone anchors as well");
    drop(copy);
    assert_eq!(lithia::testing::live_nodes().await, base, "with the last setter gone, nothing can change `t`");
}

#[derive(Clone)]
struct Outlet {
    w: Setter<u32>,
    label: String,
}

#[lithia::test]
async fn a_setter_reached_by_a_field_path_may_write() {
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, out): (SourceHandle<u32>, Outlet) = (k.clone(), Outlet { w: t.setter(), label: "o".to_string() });
            node!(|k| {
                let _ = k.get();
                out.w.set(1);
            });
        })
        .await,
        "a field path"
    );
    assert!(
        keeps_watcher(|k: &SourceHandle<u32>, t: &SourceHandle<u32>| {
            let (k, out): (SourceHandle<u32>, Outlet) = (k.clone(), Outlet { w: t.setter(), label: "o".to_string() });
            node!(move |k| {
                let _ = (k.get(), out.label.len());
                out.w.set(1);
            });
        })
        .await,
        "a field path in a move body"
    );
}

#[lithia::test]
async fn a_static_reference_as_a_moved_dependency_leaves_its_handle_outside() {
    let seen: SourceHandle<u32> = node!(0);
    let t: SourceHandle<u32> = node!(1);
    let leaked: &'static SourceHandle<u32> = Box::leak(Box::new(t.clone()));
    node!(|t| seen.set(*t.get()));
    drop(t);
    // The body moves the reference, not the handle it points to, which stays outside.
    let child: DerivedHandle<u32> = node!(move |leaked| *leaked.get() + 1);
    lithia::flush().await;
    assert_eq!(*child.get(), 2);
    let _ = lithia::testing::live_nodes().await;
    leaked.set(7);
    lithia::flush().await;
    assert_eq!((*seen.get(), *child.get()), (7, 8), "the handle outside still reaches every reader");
}

/// Makes a handle-less watcher of `k`, held by support; returns the line of its one site.
fn held_watcher(k: &SourceHandle<u32>) -> u32 {
    let k: SourceHandle<u32> = k.clone();
    let line: u32 = line!() + 1;
    node!(|k| {
        let _ = k.get();
    });
    line
}

/// Growth warnings naming `line` of this file so far.
fn growth_warnings(line: u32) -> usize {
    let at: String = format!("support.rs:{line}:");
    events()
        .lock()
        .unwrap()
        .iter()
        .filter(|event: &&lithia_test::Captured| {
            event.level == Level::WARN && event.text.contains("keep piling up") && event.text.contains(&at)
        })
        .count()
}

#[lithia::test]
async fn the_growth_warning_counts_what_support_holds_at_one_site() {
    let _ = events();
    let first: SourceHandle<u32> = node!(0);
    let mut line: u32 = 0;
    for _ in 0..600 {
        line = held_watcher(&first);
    }
    lithia::flush().await;
    drop(first); // support lets go of all 600: the site's count falls back to 0
    let _ = lithia::testing::live_nodes().await;
    let second: SourceHandle<u32> = node!(0);
    for _ in 0..400 {
        held_watcher(&second);
    }
    lithia::flush().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(growth_warnings(line), 0, "400 held now, below 1 000");
    for _ in 0..600 {
        held_watcher(&second);
    }
    lithia::flush().await;
    assert!(warned("keep piling up", line, Duration::from_secs(2)).await, "1 000 held");
    for _ in 0..9 {
        held_watcher(&second);
    }
    lithia::flush().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(growth_warnings(line), 1, "the next warning waits for 10 000");
    drop(second);
}

#[lithia::test]
async fn two_handles_of_one_node_moved_into_a_block_are_counted_apart() {
    let seen: SourceHandle<u32> = node!(0);
    let other_seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let (tx, rx): (
        oneshot::Sender<(SourceHandle<u32>, SourceHandle<u32>)>,
        oneshot::Receiver<(SourceHandle<u32>, SourceHandle<u32>)>,
    ) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let u: SourceHandle<u32> = node!(30);
    node!(|t| seen.set(*t.get()));
    node!(|u| other_seen.set(*u.get()));
    let (kept, dropped, also): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (t.clone(), t.clone(), u.clone());
    drop((t, u));
    let block: SourceHandle<()> = node!(async move {
        drop(dropped); // one of the two leased handles of `t` goes while the block runs
        let _ = tx.send((kept, also));
    });
    let (moved, moved_other): (SourceHandle<u32>, SourceHandle<u32>) = rx.await.unwrap();
    lithia::testing::settled(&block).await;
    drop(block);
    // The block has ended: the handles it moved out anchor their nodes, once each.
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    moved.set(4);
    moved_other.set(40);
    lithia::flush().await;
    assert_eq!((*seen.get(), *other_seen.get()), (4, 40));
    drop((moved, moved_other));
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn the_last_anchor_moved_into_a_body_that_only_reads_lets_go_at_once() {
    let k: SourceHandle<u32> = node!(0);
    let seen: SourceHandle<u32> = node!(0);
    let t: SourceHandle<u32> = node!(1);
    node!(|t| seen.set(*t.get()));
    lithia::flush().await;
    let base: usize = lithia::testing::live_nodes().await;
    // `t`'s only handle moves into a body that only reads it: nothing outside can change `t` now.
    let reader: DerivedHandle<u32> = node!(move |k| *k.get() + *t.get());
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base, "the reader came, `t`'s watcher went");
    assert_eq!(*reader.get(), 1);
    drop(reader);
}

/// A capture whose clone panics.
struct Brittle;

impl Clone for Brittle {
    fn clone(&self) -> Brittle {
        panic!("this capture cannot be cloned")
    }
}

#[lithia::test]
async fn a_capture_that_panics_while_cloned_leaves_later_handles_outside() {
    let seen: SourceHandle<u32> = node!(0);
    let k: SourceHandle<u32> = node!(0);
    let brittle: Brittle = Brittle;
    let failed: std::thread::Result<DerivedHandle<()>> = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        node!(|k| {
            let _ = (k.get(), &brittle);
        })
    }));
    assert!(failed.is_err(), "the expansion panicked while it took its captures");
    let t: SourceHandle<u32> = node!(1);
    node!(|t| seen.set(*t.get()));
    // A clone made now is an outside handle again, so it anchors `t` once `t` itself goes.
    let copy: SourceHandle<u32> = t.clone();
    drop(t);
    copy.set(5);
    lithia::flush().await;
    assert_eq!(*seen.get(), 5);
}

/// A scoped writer with no outside handle has ended: the watcher of what it writes lives only while something else can change
/// it, and what its body held goes, though another body keeps the writer itself in memory (spec §10.2).
#[lithia::test]
async fn a_scoped_writer_without_handles_supports_none_of_its_targets() {
    let input: SourceHandle<u32> = node!(0);
    let held: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let target: SourceHandle<u32> = node!(0);
    node!(|target| {
        let _ = target.get();
    });
    let written: SourceHandle<u32> = target.clone();
    let writer: DerivedHandle<()> = node!(|input| written.set(*input.get())).scoped();
    // Its body reads the writer, which keeps it in memory without anchoring it.
    node!(|held| {
        let _ = (held.get(), writer.get());
    });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    drop((target, written, writer));
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}
