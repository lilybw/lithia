// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sync and async, a value and a future, are treated alike.

use std::future::{Future, IntoFuture, Ready, ready};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::testing::settled;
use lithia::{DerivedHandle, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

use crate::common::{counter, runs};

/// The profile of the user `id` names, once `gate` lets the fetch through.
fn fetch_profile(gate: Arc<Notify>, id: u32, region: &str) -> impl Future<Output = String> + Send + 'static {
    let region: String = region.to_owned();
    async move {
        gate.notified().await;
        format!("{id}@{region}")
    }
}

/// Case CN: a derived body is async without being marked: one that awaits, one that is an async block and one whose
/// value is a future run as `async |…|` bodies do, and a future in parentheses is kept as the value (spec §3.1, §8).
#[lithia::test]
async fn case_cn_async_without_marking() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let user: SourceHandle<u32> = node!(7);
    let region: SourceHandle<&'static str> = node!("eu");
    // The same fetch, written four ways: three are async bodies, and the parenthesized one holds the future.
    let marked: DerivedHandle<String> =
        node!(async |user, region| { fetch_profile(gate.clone(), *user.get(), *region.get()).await });
    let awaits: DerivedHandle<String> =
        node!(|user, region| fetch_profile(gate.clone(), *user.get(), *region.get()).await);
    let returns: DerivedHandle<String> =
        node!(|user, region| fetch_profile(gate.clone(), *user.get(), *region.get()), { init: "guest".into() });
    let block: DerivedHandle<String> = node!(|user, region| async move { format!("{}@{}", user.get(), region.get()) });
    let kept: DerivedHandle<std::future::Ready<u32>> =
        node!(|user| (std::future::ready(*user.get())), { init: std::future::ready(0) });
    lithia::flush().await;
    for pending in [&marked, &awaits, &returns] {
        assert!(pending.node.state().get() == State::Pending, "an async body is pending while it waits");
    }
    assert_eq!(returns.get().as_str(), "guest", "pending with `init`");
    assert!(kept.node.state().get() == State::Ready, "a kept future is a ready value");
    assert_eq!((*kept.get()).clone().await, 7);
    gate.notify_waiters(); // each fetch is waiting: `flush` returned once every run had suspended
    for done in [&marked, &awaits, &returns, &block] {
        lithia::testing::settled(done).await;
        assert_eq!(done.get().as_str(), "7@eu");
        assert!(done.node.state().get() == State::Ready);
    }
}

/// A value that is only `IntoFuture`, as a request builder is.
struct Request(u32);

impl IntoFuture for Request {
    type Output = u32;
    type IntoFuture = Ready<u32>;

    fn into_future(self) -> Ready<u32> {
        ready(self.0)
    }
}

fn request(value: u32) -> Request {
    Request(value)
}

async fn after_a_yield(value: u32) -> u32 {
    tokio::task::yield_now().await;
    value
}

/// `value` as a boxed future, which is `Send` and not `Sync`.
fn boxed(value: u32) -> Pin<Box<dyn Future<Output = u32> + Send>> {
    Box::pin(after_a_yield(value))
}

/// `$program` for every chroma of the number `given`, each beside its name.
macro_rules! every_chroma {
    ($program:ident) => {
        [
            ("a value", $program!(given, given)),
            ("an async fn", $program!(given, after_a_yield(given))),
            ("an async block", $program!(given, async move { after_a_yield(given).await })),
            ("a future there at once", $program!(given, ready(given))),
            ("a boxed future", $program!(given, boxed(given))),
            ("only `IntoFuture`", $program!(given, request(given))),
        ]
    };
}

/// A tenth of a parent, `$emitted` in every place of a derived body, and the parent.
macro_rules! derived_bodies {
    ($given:ident, $emitted:expr) => {{
        let parent: SourceHandle<u32> = node!(30);
        // The `async move` body below takes `parent`.
        let set: SourceHandle<u32> = parent.clone();
        let own: DerivedHandle<u32> = node!(|parent| {
            let $given: u32 = *parent.get() / 10;
            emit { node: $emitted };
        });
        let looped: DerivedHandle<u32> = node!(|parent| {
            for $given in [*parent.get() / 10; 2] {
                emit { node: $emitted };
            }
        });
        let host = node!(|parent| (before, out, after) {
            tokio::task::yield_now().await;
            let $given: u32 = *parent.get() / 10;
            emit { before: $given, out: $emitted, after: $given };
        });
        let loading = node!(|parent| (outer, inner) {
            let $given: u32 = *parent.get() / 10;
            emit { outer: async move { emit { inner: $emitted }; $given } };
        });
        let returned: DerivedHandle<u32> = node!(|parent| {
            let $given: u32 = *parent.get() / 10;
            $emitted
        });
        let typed: DerivedHandle<u32> = node!(|parent| -> u32 {
            let $given: u32 = *parent.get() / 10;
            $emitted
        });
        let early: DerivedHandle<u32> = node!(async move |parent| {
            let $given: u32 = *parent.get() / 10;
            if $given > 0 {
                return $emitted;
            }
            0
        });
        let places: [(&str, DerivedHandle<u32>); 10] = [
            ("emitted", own),
            ("emitted in a loop", looped),
            ("before it", host.before.clone()),
            ("to an output", host.out.clone()),
            ("after it", host.after.clone()),
            ("in a load's code", loading.inner.clone()),
            ("given by that load", loading.outer.clone()),
            ("returned", returned),
            ("returned beside a type", typed),
            ("returned early", early),
        ];
        (set, places)
    }};
}

/// `3`, `$emitted` in every place of a source node's block.
macro_rules! source_blocks {
    ($given:ident, $emitted:expr) => {{
        let $given: u32 = 3;
        let own: SourceHandle<u32> = node!({ emit { node: $emitted }; });
        let host = node!((out) async move { emit { out: $emitted }; });
        let ending: SourceHandle<u32> = node!({ $emitted });
        let ending_async: SourceHandle<u32> = node!(async move { $emitted });
        let out: SourceHandle<u32> = host.out.clone();
        [("emitted", own), ("to an output", out), ("ending it", ending), ("ending an async one", ending_async)]
    }};
}

/// The value a node shows, and its state.
macro_rules! shown {
    ($node:expr) => {
        (*$node.get(), *$node.node.state().get())
    };
}

/// Case CV: `emit` is agnostic to chroma, and so is a returned value: wherever a `T` may stand, whatever `.await` takes
/// and gives a `T` may, and the program ends the same (spec §3.1, §3.6, §3.7, §8).
#[lithia::test]
async fn case_cv_every_chroma_in_a_derived_body() {
    for (chroma, (parent, places)) in every_chroma!(derived_bodies) {
        for (place, node) in places {
            let reader_runs: Arc<AtomicU32> = counter();
            let counted: Arc<AtomicU32> = reader_runs.clone();
            settled(&node).await;
            let _reader: DerivedHandle<()> = node!(|node| {
                node.get();
                counted.fetch_add(1, Ordering::SeqCst);
            });
            // The second gives what the first gave, so the reader runs for the first and the last alone.
            for (given, value, ran) in [(30, 3, 1), (31, 3, 1), (40, 4, 2)] {
                parent.set(given);
                settled(&parent).await;
                assert_eq!((shown!(node), runs(&reader_runs)), ((value, State::Ready), ran), "{chroma} {place}");
            }
            parent.set(30);
        }
    }
}

#[lithia::test]
async fn case_cv_every_chroma_in_a_source_block() {
    for (chroma, places) in every_chroma!(source_blocks) {
        for (place, node) in places {
            settled(&node).await;
            assert_eq!(shown!(node), (3, State::Ready), "{chroma} {place}");
        }
    }
}

/// The later of two emits stands, of one run and of two, though what the first gives is there last.
#[lithia::test]
async fn case_cv_the_later_emit_stands() {
    /// Emits a `1` that waits, and `$emitted` once `later`: in the same run, or in the next.
    macro_rules! over_a_future_that_waits {
        ($given:ident, $emitted:expr) => {
            [false, true].map(|same_run: bool| {
                let gate: Arc<Notify> = Arc::default();
                let (opened, later): (Arc<Notify>, SourceHandle<bool>) = (gate.clone(), node!(same_run));
                let node: DerivedHandle<u32> = node!(|later| {
                    let $given: u32 = 2;
                    if *same_run || !*later.get() {
                        let gate: Arc<Notify> = gate.clone();
                        emit {
                            node: async move {
                                gate.notified().await;
                                1
                            },
                        };
                    }
                    if *later.get() {
                        emit { node: $emitted };
                    }
                });
                (same_run, opened, later, node)
            })
        };
    }
    for (chroma, programs) in every_chroma!(over_a_future_that_waits) {
        for (same_run, gate, later, node) in programs {
            lithia::flush().await;
            later.set(true);
            until(|| shown!(node) == (2, State::Ready)).await;
            gate.notify_one();
            // The first future has given its value, or was dropped.
            until(|| Arc::strong_count(&gate) == 2).await;
            assert_eq!(shown!(node), (2, State::Ready), "{chroma}, in one run: {same_run}");
        }
    }
}
