// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CV: `emit` is agnostic to chroma. Wherever a `T` may stand, whatever `.await` takes and gives a `T`
//! may, and the program ends the same: each table writes a program once and runs it with every chroma of the
//! value given, a future is awaited, and in parentheses it is kept as the value (spec §3.1, §3.6, §3.7, §8).

use std::future::{Future, IntoFuture, Ready};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

use crate::common::{counter, runs};

/// A value that is only `IntoFuture`, as a request builder is.
#[derive(Clone, Default, PartialEq, Debug)]
struct Request<T>(T);

impl<T> IntoFuture for Request<T> {
    type Output = T;
    type IntoFuture = Ready<T>;

    fn into_future(self) -> Ready<T> {
        std::future::ready(self.0)
    }
}

/// What a gated future waits at: it says that it was polled, and gives once opened.
#[derive(Default)]
struct Gate {
    polled: Notify,
    open: Notify,
}

/// A value that is only `IntoFuture`, and whose future is gated.
struct GatedRequest(Arc<Gate>, u32);

impl IntoFuture for GatedRequest {
    type Output = u32;
    type IntoFuture = Pin<Box<dyn Future<Output = u32> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(once_opened(self.0, self.1))
    }
}

/// `value`, once `gate` is opened.
async fn once_opened(gate: Arc<Gate>, value: u32) -> u32 {
    gate.polled.notify_one();
    gate.open.notified().await;
    value
}

/// `value`, a poll later.
async fn after_a_yield<T>(value: T) -> T {
    tokio::task::yield_now().await;
    value
}

/// `value` as a boxed future, which is `Send` and not `Sync`.
fn boxed<T: Send + 'static>(value: T) -> Pin<Box<dyn Future<Output = T> + Send>> {
    Box::pin(after_a_yield(value))
}

static NUMBERS: [u32; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

/// A borrow of `number` that lasts, for an `async` block that isn't `move` to capture.
fn lasting(number: u32) -> &'static u32 {
    &NUMBERS[number as usize]
}

/// The rows of `$program` for the chromas an async body returns too: there a returned `Request(..)` is kept as
/// the value (docs/known_bugs.md).
macro_rules! every_chroma_an_async_body_returns {
    ($program:ident, $parent:ident, $given:ident) => {{
        let mut rows: Vec<_> = $program!($parent, $given, $given);
        rows.extend($program!($parent, $given, after_a_yield($given)));
        rows.extend($program!($parent, $given, {
            let held: &'static u32 = lasting($given);
            async {
                tokio::task::yield_now().await;
                *held
            }
        }));
        rows.extend($program!($parent, $given, async move {
            tokio::task::yield_now().await;
            $given
        }));
        rows.extend($program!($parent, $given, std::future::ready($given)));
        rows.extend($program!($parent, $given, boxed($given)));
        rows
    }};
}

/// The rows of `$program` for every chroma of the number `$given`.
macro_rules! every_chroma {
    ($program:ident, $parent:ident, $given:ident) => {{
        let mut rows: Vec<_> = every_chroma_an_async_body_returns!($program, $parent, $given);
        rows.extend($program!($parent, $given, Request($given)));
        rows
    }};
}

/// The rows of `$program` for every gated future of `$value`, each with a gate of its own.
macro_rules! every_gated_chroma {
    ($program:ident, $gate:ident, $value:tt) => {{
        let mut rows: Vec<_> = $program!($gate, $value, once_opened($gate, $value));
        rows.extend($program!($gate, $value, {
            let gate: Arc<Gate> = $gate.clone();
            async move { once_opened(gate, $value).await }
        }));
        rows.extend($program!($gate, $value, {
            let boxed: Pin<Box<dyn Future<Output = u32> + Send>> = Box::pin(once_opened($gate, $value));
            boxed
        }));
        rows.extend($program!($gate, $value, GatedRequest($gate, $value)));
        rows
    }};
}

/// Names each node of a program by its place and the chroma given there.
fn named<N, const PLACES: usize>(chroma: &str, places: [(&str, N); PLACES]) -> Vec<(String, N)> {
    places.map(|(place, node): (&str, N)| (format!("{place}, given `{chroma}`"), node)).into()
}

/// `value`, out of the borrow a node gives it in.
fn owned<T: Clone>(value: &T) -> T {
    value.clone()
}

/// The value a node shows, and its state.
macro_rules! shown {
    ($node:expr) => {
        (owned(&*$node.get()), owned(&*$node.node.state().get()))
    };
}

/// Waits for each row's node, and asserts that it is `Ready` with `$value`.
macro_rules! assert_every_row_gives {
    ($rows:expr, $value:expr) => {
        for (row, node) in &$rows {
            lithia::testing::settled(node).await;
            assert_eq!(shown!(node), ($value, State::Ready), "{row}");
        }
    };
}

/// An `emit` of the node's value, of an output and of two, in a plain body, one that awaits and one marked.
macro_rules! emitting_bodies {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let own: DerivedHandle<u32> = node!(|$parent| {
            let $given: u32 = *$parent.get() / 10;
            emit { node: $emitted };
        });
        let own_awaiting: DerivedHandle<u32> = node!(|$parent| {
            tokio::task::yield_now().await;
            let $given: u32 = *$parent.get() / 10;
            emit { node: $emitted };
        });
        let own_marked: DerivedHandle<u32> = node!(async |$parent| {
            let $given: u32 = *$parent.get() / 10;
            emit { node: $emitted };
        });
        let alone = node!(|$parent| (out) {
            let $given: u32 = *$parent.get() / 10;
            emit { out: $emitted };
        });
        let alone_awaiting = node!(|$parent| (out) {
            tokio::task::yield_now().await;
            let $given: u32 = *$parent.get() / 10;
            emit { out: $emitted };
        });
        let alone_marked = node!(async |$parent| (out) {
            let $given: u32 = *$parent.get() / 10;
            emit { out: $emitted };
        });
        let last = node!(|$parent| (first, second) {
            let $given: u32 = *$parent.get() / 10;
            emit { first: $given, second: $emitted };
        });
        let last_awaiting = node!(|$parent| (first, second) {
            tokio::task::yield_now().await;
            let $given: u32 = *$parent.get() / 10;
            emit { first: $given, second: $emitted };
        });
        let last_marked = node!(async |$parent| (first, second) {
            let $given: u32 = *$parent.get() / 10;
            emit { first: $given, second: $emitted };
        });
        let ahead = node!(|$parent| (first, second) {
            let $given: u32 = *$parent.get() / 10;
            emit { first: $emitted, second: $given };
        });
        let ahead_awaiting = node!(|$parent| (first, second) {
            tokio::task::yield_now().await;
            let $given: u32 = *$parent.get() / 10;
            emit { first: $emitted, second: $given };
        });
        let ahead_marked = node!(async |$parent| (first, second) {
            let $given: u32 = *$parent.get() / 10;
            emit { first: $emitted, second: $given };
        });
        named(stringify!($emitted), [
            ("`emit { node }` in a plain body", own),
            ("`emit { node }` in a body that awaits", own_awaiting),
            ("`emit { node }` in a marked body", own_marked),
            ("`emit { out }` in a plain body", alone.out.clone()),
            ("`emit { out }` in a body that awaits", alone_awaiting.out.clone()),
            ("`emit { out }` in a marked body", alone_marked.out.clone()),
            ("the value beside a later chroma, plain", last.first.clone()),
            ("the chroma after a value, plain", last.second.clone()),
            ("the value beside a later chroma, awaiting", last_awaiting.first.clone()),
            ("the chroma after a value, awaiting", last_awaiting.second.clone()),
            ("the value beside a later chroma, marked", last_marked.first.clone()),
            ("the chroma after a value, marked", last_marked.second.clone()),
            ("the chroma before a value, plain", ahead.first.clone()),
            ("the value beside an earlier chroma, plain", ahead.second.clone()),
            ("the chroma before a value, awaiting", ahead_awaiting.first.clone()),
            ("the value beside an earlier chroma, awaiting", ahead_awaiting.second.clone()),
            ("the chroma before a value, marked", ahead_marked.first.clone()),
            ("the value beside an earlier chroma, marked", ahead_marked.second.clone()),
        ])
    }};
}

/// An `emit` in the code of a load, itself a future an `emit` was given.
macro_rules! emitting_loads {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let host = node!(|$parent| (outer, inner) {
            let $given: u32 = *$parent.get() / 10;
            emit {
                outer: async move {
                    emit { inner: $emitted };
                    tokio::task::yield_now().await;
                    $given
                },
            };
        });
        named(stringify!($emitted), [
            ("an `emit` in a load's code", host.inner.clone()),
            ("what that load gives after it", host.outer.clone()),
        ])
    }};
}

/// The value a plain derived body returns.
macro_rules! returning_plain_bodies {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let returned: DerivedHandle<u32> = node!(|$parent| {
            let $given: u32 = *$parent.get() / 10;
            $emitted
        });
        named(stringify!($emitted), [("returned by a plain body", returned)])
    }};
}

/// The value a derived body returns, one that awaits and one marked.
macro_rules! returning_async_bodies {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let awaiting: DerivedHandle<u32> = node!(|$parent| {
            tokio::task::yield_now().await;
            let $given: u32 = *$parent.get() / 10;
            $emitted
        });
        let marked: DerivedHandle<u32> = node!(async |$parent| {
            let $given: u32 = *$parent.get() / 10;
            $emitted
        });
        let early: DerivedHandle<u32> = node!(async |$parent| {
            let $given: u32 = *$parent.get() / 10;
            if $given > 0 {
                return $emitted;
            }
            0
        });
        named(
            stringify!($emitted),
            [
                ("returned by a body that awaits", awaiting),
                ("returned by a marked body", marked),
                ("returned early by a marked body", early),
            ],
        )
    }};
}

/// An `emit` in a source node's block, plain and `async`.
macro_rules! emitting_source_blocks {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let own: SourceHandle<u32> = node!({
            let $given: u32 = 3;
            emit { node: $emitted };
        });
        let own_async: SourceHandle<u32> = node!(async move {
            let $given: u32 = 3;
            emit { node: $emitted };
        });
        let alone = node!((out) {
            let $given: u32 = 3;
            emit { out: $emitted };
        });
        let alone_async = node!((out) async move {
            let $given: u32 = 3;
            emit { out: $emitted };
        });
        named(stringify!($emitted), [
            ("`emit { node }` in a source block", own),
            ("`emit { node }` in an async source block", own_async),
            ("`emit { out }` in a source block", alone.out.clone()),
            ("`emit { out }` in an async source block", alone_async.out.clone()),
        ])
    }};
}

/// The value a plain source block ends with.
macro_rules! returning_source_blocks {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let returned: SourceHandle<u32> = node!({
            let $given: u32 = 3;
            $emitted
        });
        named(stringify!($emitted), [("ending a source block", returned)])
    }};
}

/// The value an `async` source block ends with.
macro_rules! returning_async_source_blocks {
    ($parent:ident, $given:ident, $emitted:expr) => {{
        let returned: SourceHandle<u32> = node!(async move {
            let $given: u32 = 3;
            $emitted
        });
        named(stringify!($emitted), [("ending an async source block", returned)])
    }};
}

#[lithia::test]
async fn case_cv_every_chroma_emitted_by_a_derived_body_follows_the_parent() {
    let parent: SourceHandle<u32> = node!(30);
    let rows: Vec<(String, DerivedHandle<u32>)> = every_chroma!(emitting_bodies, parent, given);
    assert_every_row_gives!(rows, 3);
    parent.set(40);
    assert_every_row_gives!(rows, 4);
    // The second change may come while the loads of the first are under way.
    parent.set(50);
    parent.set(60);
    assert_every_row_gives!(rows, 6);
}

#[lithia::test]
async fn case_cv_no_load_of_an_old_run_lands() {
    /// A node loading by its parent, `0` or `1`, each through a gate of its own.
    macro_rules! loading_by_the_parent {
        ($gate:ident, $given:ident, $loaded:expr) => {{
            let gates: [Arc<Gate>; 2] = Default::default();
            let held: [Arc<Gate>; 2] = gates.clone();
            let parent: SourceHandle<u32> = node!(0);
            let node: DerivedHandle<u32> = node!(|parent| {
                let $given: u32 = *parent.get();
                let $gate: Arc<Gate> = gates[$given as usize].clone();
                emit { node: $loaded };
            });
            vec![(stringify!($loaded), held, parent, node)]
        }};
    }
    for (row, [old, new], parent, node) in every_gated_chroma!(loading_by_the_parent, gate, given) {
        old.polled.notified().await;
        parent.set(1);
        new.open.notify_one();
        until(|| shown!(node) == (1, State::Ready)).await;
        // The load of the first run would land now, after that of the second, had it not been superseded.
        old.open.notify_one();
        lithia::testing::settled(&node).await;
        assert_eq!(shown!(node), (1, State::Ready), "{row}");
    }
}

#[lithia::test]
async fn case_cv_every_chroma_is_returned_as_it_is_emitted() {
    let parent: SourceHandle<u32> = node!(30);
    let mut rows: Vec<(String, DerivedHandle<u32>)> = every_chroma!(returning_plain_bodies, parent, given);
    rows.extend(every_chroma_an_async_body_returns!(returning_async_bodies, parent, given));
    assert_every_row_gives!(rows, 3);
    parent.set(40);
    assert_every_row_gives!(rows, 4);
}

#[lithia::test]
async fn case_cv_every_chroma_in_a_source_block() {
    let mut rows: Vec<(String, SourceHandle<u32>)> = every_chroma!(emitting_source_blocks, parent, given);
    rows.extend(every_chroma!(returning_source_blocks, parent, given));
    rows.extend(every_chroma_an_async_body_returns!(returning_async_source_blocks, parent, given));
    assert_every_row_gives!(rows, 3);
}

#[lithia::test]
async fn case_cv_every_chroma_emitted_by_a_loads_own_code() {
    let parent: SourceHandle<u32> = node!(30);
    let rows: Vec<(String, DerivedHandle<u32>)> = every_chroma!(emitting_loads, parent, given);
    assert_every_row_gives!(rows, 3);
    parent.set(40);
    assert_every_row_gives!(rows, 4);
}

#[lithia::test]
async fn case_cv_the_arms_of_a_match_emit_different_chromas_to_one_output() {
    let parent: SourceHandle<u32> = node!(0);
    let picked = node!(|parent| (out) {
        let given: u32 = *parent.get();
        match given % 7 {
            0 => emit { out: given },
            1 => emit { out: after_a_yield(given) },
            2 => {
                let held: &'static u32 = lasting(given);
                emit { out: async { after_a_yield(*held).await } };
            }
            3 => emit { out: async move { after_a_yield(given).await } },
            4 => emit { out: std::future::ready(given) },
            5 => emit { out: boxed(given) },
            _ => emit { out: Request(given) },
        }
    });
    let rows: [(String, DerivedHandle<u32>); 1] = [("the output of a `match`".to_string(), picked.out.clone())];
    // Every arm, then the first again after the last.
    for given in [0, 1, 2, 3, 4, 5, 6, 0] {
        parent.set(given);
        assert_every_row_gives!(rows, given);
    }
}

#[lithia::test]
async fn case_cv_a_value_that_is_not_copy() {
    /// A node emitting each chroma of the parent's `String`.
    macro_rules! naming {
        ($parent:ident, $name:ident, $emitted:expr) => {{
            let node: DerivedHandle<String> = node!(|$parent| {
                let $name: String = owned(&*$parent.get());
                emit { node: $emitted };
            });
            (stringify!($emitted).to_string(), node)
        }};
    }
    let parent: SourceHandle<String> = node!("first".to_string());
    let rows: [(String, DerivedHandle<String>); 6] = [
        naming!(parent, name, name),
        naming!(parent, name, after_a_yield(name)),
        naming!(parent, name, async move { after_a_yield(name).await }),
        naming!(parent, name, std::future::ready(name)),
        naming!(parent, name, boxed(name)),
        naming!(parent, name, Request(name)),
    ];
    assert_every_row_gives!(rows, "first".to_string());
    parent.set("second".to_string());
    assert_every_row_gives!(rows, "second".to_string());
}

#[lithia::test]
async fn case_cv_an_equal_result_reruns_no_reader() {
    let parent: SourceHandle<u32> = node!(30);
    let mut rows: Vec<(String, DerivedHandle<u32>)> = every_chroma!(emitting_bodies, parent, given);
    rows.extend(every_chroma!(returning_plain_bodies, parent, given));
    rows.extend(every_chroma_an_async_body_returns!(returning_async_bodies, parent, given));
    assert_every_row_gives!(rows, 3);

    let readers: Vec<(&str, Arc<AtomicU32>, DerivedHandle<()>)> = rows
        .iter()
        .map(|(row, read): &(String, DerivedHandle<u32>)| {
            let shown: Arc<AtomicU32> = counter();
            let reader: DerivedHandle<()> = node!(|read| {
                read.get();
                shown.fetch_add(1, Ordering::SeqCst);
            });
            (row.as_str(), shown, reader)
        })
        .collect();
    lithia::testing::settled(&parent).await;
    let before: Vec<u32> =
        readers.iter().map(|(_, shown, _): &(&str, Arc<AtomicU32>, DerivedHandle<()>)| runs(shown)).collect();

    // Every body reruns, and gives what it gave.
    parent.set(31);
    lithia::testing::settled(&parent).await;
    for ((row, shown, _), before) in readers.iter().zip(&before) {
        assert_eq!(runs(shown), *before, "{row}");
    }
    // The readers are there to rerun.
    parent.set(40);
    lithia::testing::settled(&parent).await;
    for ((row, shown, _), before) in readers.iter().zip(&before) {
        assert_eq!(runs(shown), before + 1, "{row}");
    }
}

#[lithia::test]
async fn case_cv_the_later_emit_stands() {
    /// Source blocks that emit a gated `1` and then `$second`, one with an `.await` between the two.
    macro_rules! in_source_blocks {
        ($gate:ident, $value:tt, $first:expr, $given:ident, $second:expr) => {{
            let $gate: Arc<Gate> = Arc::default();
            let of_plain: Arc<Gate> = $gate.clone();
            let plain: SourceHandle<u32> = node!({
                let $given: u32 = 2;
                emit { node: $first };
                emit { node: $second };
            });
            let $gate: Arc<Gate> = Arc::default();
            let of_awaiting: Arc<Gate> = $gate.clone();
            let awaiting: SourceHandle<u32> = node!(async move {
                let $given: u32 = 2;
                emit { node: $first };
                tokio::task::yield_now().await;
                emit { node: $second };
            });
            let row: String = format!("`{}` then `{}`", stringify!($first), stringify!($second));
            vec![
                (format!("{row} in a source block"), of_plain, plain),
                (format!("{row} in an async source block"), of_awaiting, awaiting),
            ]
        }};
    }
    /// The same in derived bodies, a plain one and a marked one writing an output.
    macro_rules! in_derived_bodies {
        ($gate:ident, $value:tt, $first:expr, $given:ident, $second:expr) => {{
            let parent: SourceHandle<u32> = node!(2);
            let $gate: Arc<Gate> = Arc::default();
            let of_plain: Arc<Gate> = $gate.clone();
            let plain: DerivedHandle<u32> = node!(|parent| {
                let $gate: Arc<Gate> = $gate.clone();
                let $given: u32 = *parent.get();
                emit { node: $first };
                emit { node: $second };
            });
            let $gate: Arc<Gate> = Arc::default();
            let of_marked: Arc<Gate> = $gate.clone();
            let marked = node!(async |parent| (out) {
                let $gate: Arc<Gate> = $gate.clone();
                let $given: u32 = *parent.get();
                emit { out: $first };
                emit { out: $second };
            });
            let row: String = format!("`{}` then `{}`", stringify!($first), stringify!($second));
            vec![
                (format!("{row} in a plain body"), of_plain, plain),
                (format!("{row} to an output of a marked body"), of_marked, marked.out.clone()),
            ]
        }};
    }
    /// The rows of `$second` after each gated first future, in source blocks and in derived bodies.
    macro_rules! blocks_after_a_gated_future {
        ($parent:ident, $given:ident, $second:expr) => {{
            macro_rules! program {
                ($gate:ident, $value:tt, $first:expr) => {
                    in_source_blocks!($gate, $value, $first, $given, $second)
                };
            }
            every_gated_chroma!(program, gate, 1)
        }};
    }
    macro_rules! bodies_after_a_gated_future {
        ($parent:ident, $given:ident, $second:expr) => {{
            macro_rules! program {
                ($gate:ident, $value:tt, $first:expr) => {
                    in_derived_bodies!($gate, $value, $first, $given, $second)
                };
            }
            every_gated_chroma!(program, gate, 1)
        }};
    }
    /// A value, then `$second`.
    macro_rules! after_a_value {
        ($parent:ident, $given:ident, $second:expr) => {{
            let over: SourceHandle<u32> = node!({
                let $given: u32 = 2;
                emit { node: 1u32 };
                emit { node: $second };
            });
            named(stringify!($second), [("after a value", over)])
        }};
    }
    /// Opens each row's gate once the node shows the later `2`, and asserts that it still does.
    macro_rules! assert_no_first_future_lands {
        ($rows:expr) => {
            for (row, gate, node) in &$rows {
                until(|| shown!(node) == (2, State::Ready)).await;
                // The first future would land now, after the second, had the second not superseded it.
                gate.open.notify_one();
                lithia::testing::settled(node).await;
                assert_eq!(shown!(node), (2, State::Ready), "{row}");
            }
        };
    }

    let blocks: Vec<(String, Arc<Gate>, SourceHandle<u32>)> = every_chroma!(blocks_after_a_gated_future, parent, given);
    assert_no_first_future_lands!(blocks);
    let bodies: Vec<(String, Arc<Gate>, DerivedHandle<u32>)> =
        every_chroma!(bodies_after_a_gated_future, parent, given);
    assert_no_first_future_lands!(bodies);
    let over_values: Vec<(String, SourceHandle<u32>)> = every_chroma!(after_a_value, parent, given);
    assert_every_row_gives!(over_values, 2);
}

#[lithia::test]
async fn case_cv_awaiting_it_oneself_changes_the_order_not_the_result() {
    /// One node that emits a gated future as it is, and one that awaits it in the `emit`.
    macro_rules! loading {
        ($gate:ident, $value:expr, $loaded:expr) => {{
            let $gate: Arc<Gate> = Arc::default();
            let handed_gate: Arc<Gate> = $gate.clone();
            let handed = node!((a, done) async move {
                emit { a: $loaded };
                emit { done: true };
            });
            let $gate: Arc<Gate> = Arc::default();
            let awaited_gate: Arc<Gate> = $gate.clone();
            let awaited = node!((a, done) async move {
                emit { a: $loaded.await };
                emit { done: true };
            });
            let nodes: [(SourceHandle<u32>, SourceHandle<bool>); 2] =
                [(handed.a.clone(), handed.done.clone()), (awaited.a.clone(), awaited.done.clone())];
            vec![(stringify!($loaded), handed_gate, awaited_gate, nodes)]
        }};
    }
    for (row, handed_gate, awaited_gate, [handed, awaited]) in every_gated_chroma!(loading, gate, 5) {
        until(|| *handed.1.get()).await;
        assert_eq!(shown!(handed.0), (0, State::Pending), "{row}");

        awaited_gate.polled.notified().await;
        assert_eq!(shown!(awaited.1), (false, State::Pending), "{row}");

        handed_gate.open.notify_one();
        awaited_gate.open.notify_one();
        for (a, done) in [handed, awaited] {
            lithia::testing::settled(&a).await;
            lithia::testing::settled(&done).await;
            assert_eq!(shown!(a), (5, State::Ready), "{row}");
            assert_eq!(shown!(done), (true, State::Ready), "{row}");
        }
    }
}

#[lithia::test]
async fn case_cv_parentheses_keep_a_future_as_the_value() {
    let parent: SourceHandle<u32> = node!(3);
    let own: DerivedHandle<Ready<u32>> = node!(|parent| { emit { node: (std::future::ready(*parent.get())) }; }, {
        init: std::future::ready(0)
    });
    let host = node!(|parent| (out { init: std::future::ready(0) }) {
        emit { out: (std::future::ready(*parent.get())) };
    });
    let request: DerivedHandle<Request<u32>> = node!(|parent| {
        emit { node: (Request(*parent.get())) };
    });
    lithia::testing::settled(&parent).await;

    assert_eq!(owned(&*own.get()).into_inner(), 3);
    assert_eq!(owned(&*host.out.get()).into_inner(), 3);
    assert_eq!(*request.get(), Request(3));
}

#[lithia::test]
async fn case_cv_only_a_node_given_a_future_is_pending() {
    /// Asserts that a node given `$loaded` is `Pending` until the gate is opened.
    macro_rules! pending {
        ($gate:ident, $value:expr, $loaded:expr) => {{
            let $gate: Arc<Gate> = Arc::default();
            let opened: Arc<Gate> = $gate.clone();
            let node: SourceHandle<u32> = node!({
                emit { node: $loaded };
            });
            vec![(stringify!($loaded), opened, node)]
        }};
    }
    let given_a_value: SourceHandle<u32> = node!({
        emit { node: 7u32 };
    });
    assert_eq!(shown!(given_a_value), (7, State::Ready));

    for (row, gate, node) in every_gated_chroma!(pending, gate, 7) {
        assert_eq!(*node.node.state().get(), State::Pending, "{row}");
        gate.open.notify_one();
        lithia::testing::settled(&node).await;
        assert_eq!(shown!(node), (7, State::Ready), "{row}");
    }
}
