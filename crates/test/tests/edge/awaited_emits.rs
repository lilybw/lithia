// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The root declaration of a source node, a block that emits its value, and emits of values that can be awaited: the
//! value's type says whether an emit waits, and a body that waits for nothing runs at once (spec §3.1, §3.6, §3.7).

use std::cell::Cell;
use std::future::{Ready, ready};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::testing::settled;
use lithia::{DerivedHandle, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

async fn load() -> u32 {
    tokio::task::yield_now().await;
    4
}

async fn name(of: u32) -> String {
    tokio::task::yield_now().await;
    format!("n{of}")
}

fn compute() -> u32 {
    3
}

/// A future that owns what it needs, built from a borrow.
fn length(text: &str) -> impl Future<Output = u32> + Send + use<> {
    let length: u32 = text.len() as u32;
    async move {
        tokio::task::yield_now().await;
        length
    }
}

/// A type with no default.
#[derive(Clone, Debug, PartialEq)]
struct Meters(u32);

fn state(node: &SourceHandle<u32>) -> State {
    *node.node.state().get()
}

#[lithia::test]
async fn a_block_whose_last_act_emits_a_future_is_the_shorthand() {
    let short: SourceHandle<u32> = node!(load());
    let root: SourceHandle<u32> = node!({ emit { node: load() } });
    let started: [(State, u32); 2] = [&short, &root].map(|node: &SourceHandle<u32>| (state(node), *node.get()));
    assert_eq!(started, [(State::Pending, 0); 2]);
    for node in [&short, &root] {
        settled(node).await;
        assert_eq!((state(node), *node.get()), (State::Ready, 4));
        node.set(5);
        assert_eq!(*node.get(), 5);
    }
}

#[lithia::test]
async fn a_name_is_called_and_what_it_gives_awaited() {
    let called: SourceHandle<u32> = node!({ emit { node: compute } });
    assert_eq!((state(&called), *called.get()), (State::Ready, 3));
    let awaited: SourceHandle<u32> = node!({ emit { node: load } });
    assert_eq!(state(&awaited), State::Pending);
    settled(&awaited).await;
    assert_eq!(*awaited.get(), 4);
}

#[lithia::test]
async fn a_value_in_parentheses_is_emitted_as_it_is() {
    let future: SourceHandle<Ready<u32>> = node!({ emit { node: (ready(2)) } });
    assert_eq!(*future.node.state().get(), State::Ready);
    let function: SourceHandle<fn() -> u32> = node!({ emit { node: (compute as fn() -> u32) } });
    assert_eq!((function.get())(), 3);
}

#[lithia::test]
async fn a_block_that_waits_for_nothing_runs_at_once_and_borrows() {
    let text: String = String::from("ab");
    let borrowed: &str = &text;
    let not_send: Rc<Cell<u32>> = Rc::default();
    let node: SourceHandle<usize> = node!({
        let counted: Rc<Cell<u32>> = Rc::clone(&not_send);
        emit { node: 0 };
        for _ in 0..3 {
            counted.set(counted.get() + 1);
            emit { node: borrowed.len() + counted.get() as usize };
        }
    });
    assert_eq!((*node.get(), not_send.get()), (5, 3));
    assert_eq!(*node.node.state().get(), State::Ready);
}

#[lithia::test]
async fn the_code_before_a_blocks_last_emit_runs_in_the_call_and_may_borrow() {
    let text: String = String::from("abc");
    let ran: Rc<Cell<bool>> = Rc::default();
    let node: SourceHandle<u32> = node!({
        ran.set(true);
        emit { node: length(&text) }
    });
    assert!(ran.get());
    assert_eq!(state(&node), State::Pending);
    settled(&node).await;
    assert_eq!(*node.get(), 3);
}

#[lithia::test]
async fn a_block_goes_on_after_an_emit_in_the_middle_that_waits() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let (opened, before, after): (Arc<Notify>, Arc<AtomicU32>, Arc<AtomicU32>) =
        (gate.clone(), Arc::default(), Arc::default());
    let (started, went_on): (Arc<AtomicU32>, Arc<AtomicU32>) = (before.clone(), after.clone());
    let wait = move || async move {
        opened.notified().await;
        2
    };
    let node: SourceHandle<u32> = node!({
        let (wait, started, went_on) = (wait, started, went_on);
        emit { node: 1 };
        started.store(1, Ordering::SeqCst);
        emit { node: wait() };
        went_on.store(1, Ordering::SeqCst);
        emit { node: 3 };
    });
    // What stands before the wait has run in the call, and what it emitted is the node's value.
    assert_eq!((*node.get(), before.load(Ordering::SeqCst), after.load(Ordering::SeqCst)), (1, 1, 0));
    assert_eq!(state(&node), State::Ready);
    lithia::flush().await;
    assert_eq!(state(&node), State::Ready, "an item keeps the node `Ready` while its run goes on");
    gate.notify_one();
    until(|| *node.get() == 3).await;
    assert_eq!(after.load(Ordering::SeqCst), 1);
}

#[lithia::test]
async fn a_write_stops_a_block_that_waits() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opened: Arc<Notify> = gate.clone();
    let node: SourceHandle<u32> = node!({
        let opened: Arc<Notify> = opened;
        emit { node: 1 };
        emit {
            node: async move {
                opened.notified().await;
                2
            },
        };
        emit { node: 3 };
    });
    lithia::flush().await;
    node.set(9);
    gate.notify_one();
    settled(&node).await;
    assert_eq!(*node.get(), 9);
}

#[lithia::test]
async fn a_block_that_may_wait_and_does_not_get_there_has_run_whole() {
    let node: SourceHandle<u32> = node!({
        emit { node: 1 };
        if std::hint::black_box(true) {
            return;
        }
        emit { node: load() };
    });
    assert_eq!((state(&node), *node.get()), (State::Ready, 1));
}

#[lithia::test]
async fn values_one_emit_awaits_are_awaited_together_and_land_as_one() {
    let (left, right): (Arc<Notify>, Arc<Notify>) = Default::default();
    let (tell_left, tell_right): (Arc<Notify>, Arc<Notify>) = (left.clone(), right.clone());
    // Each waits for the other to have started, so awaited in turn they would never end.
    let host = node!((a, b) {
        emit {
            a: async move { tell_right.notify_one(); left.notified().await; 1u32 },
            b: async move { tell_left.notify_one(); right.notified().await; 2u32 },
            node: 7u32,
        }
    });
    assert_eq!(*host.node.get(), 0, "nothing lands before all are there");
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (host.a.clone(), host.b.clone());
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let _pairs: DerivedHandle<()> = node!(|a, b| seen.lock().unwrap().push((*a.get(), *b.get())));
    until(|| *host.b.get() == 2).await;
    lithia::flush().await;
    assert_eq!((*host.node.get(), *host.a.get()), (7, 1));
    assert!(seen.lock().unwrap().iter().all(|pair: &(u32, u32)| [(0, 0), (1, 2)].contains(pair)));
}

#[lithia::test]
async fn an_output_is_awaited_in_every_body() {
    let source = node!((last: u32) { emit { node: 1u32, last: load() } });
    let marked = node!((last: u32) async { emit { node: 1u32, last: load() } });
    let n: SourceHandle<u32> = node!(1);
    let derived = node!(|n| (last: String) {
        emit { last: name(*n.get()) };
        *n.get() * 2
    });
    until(|| *source.last.get() == 4 && *marked.last.get() == 4 && *derived.last.get() == "n1").await;
    n.set(2);
    until(|| *derived.last.get() == "n2").await;
    assert_eq!((*source.node.get(), *marked.node.get(), *derived.node.get()), (1, 1, 4));
}

#[lithia::test]
async fn an_async_block_awaits_what_it_emits() {
    let node: SourceHandle<u32> = node!(async {
        emit { node: load() };
        emit { node: load().await + 1 };
    });
    until(|| *node.get() == 5).await;
}

#[lithia::test]
async fn a_derived_body_awaits_what_it_emits_and_may_borrow_its_captures() {
    let n: SourceHandle<u32> = node!(1);
    let text: String = String::from("ab");
    let node: DerivedHandle<u32> = node!(|n| {
        emit { node: *n.get() };
        // Borrows the capture across the wait, as an async body may.
        emit { node: async { text.len() as u32 + load().await } };
        emit { node: *n.get() + 100 };
    });
    until(|| *node.get() == 101).await;
    n.set(2);
    until(|| *node.get() == 102).await;
}

#[lithia::test]
async fn a_derived_body_that_waits_for_nothing_is_synchronous() {
    let n: SourceHandle<u32> = node!(1);
    let node: DerivedHandle<u32> = node!(|n| {
        let not_send: Rc<u32> = Rc::new(*n.get());
        emit { node: *not_send };
        emit { node: *not_send + 1 };
    });
    lithia::flush().await;
    assert_eq!(*node.get(), 2);
    let seen: Arc<Mutex<Vec<State>>> = Arc::default();
    let _states: DerivedHandle<()> = node!(|node.node.state() as state| seen.lock().unwrap().push(*state.get()));
    lithia::flush().await;
    n.set(5);
    lithia::flush().await;
    assert_eq!(*node.get(), 6);
    assert_eq!(*seen.lock().unwrap(), [State::Ready], "its run never shows `Pending`");
}

#[lithia::test]
async fn a_value_returned_after_emits_is_awaited() {
    let n: SourceHandle<u32> = node!(1);
    let node: DerivedHandle<u32> = node!(|n| {
        emit { node: *n.get() };
        load()
    });
    until(|| *node.get() == 4).await;
    let source: SourceHandle<u32> = node!({
        emit { node: 1 };
        load()
    });
    assert_eq!(*source.get(), 1);
    until(|| *source.get() == 4).await;
}

#[lithia::test]
async fn an_emit_in_a_closure_or_a_nested_async_block_is_the_bodys() {
    let node: SourceHandle<u32> = node!({
        (1..=3).for_each(|n: u32| emit { node: n });
    });
    assert_eq!((state(&node), *node.get()), (State::Ready, 3));
    let nested: SourceHandle<u32> = node!(async {
        let inner = async { emit { node: load() } };
        inner.await;
    });
    until(|| *nested.get() == 4).await;
}

#[lithia::test]
async fn a_later_emit_takes_the_type_an_earlier_one_fixed() {
    let node: SourceHandle<Vec<u32>> = node!({
        emit { node: vec![1u32] };
        emit { node: Default::default() };
        emit { node: [2u32, 3].into_iter().collect() };
    });
    assert_eq!(*node.get(), [2, 3]);
}

#[lithia::test]
async fn a_block_or_a_value_that_awaits_is_async_without_a_mark() {
    let id: u32 = 7;
    let value: SourceHandle<u32> = node!(load().await);
    let named: SourceHandle<String> = node!(name(*id).await);
    let block: SourceHandle<u32> = node!({
        let loaded: u32 = load().await;
        emit { node: loaded };
        emit { node: loaded + *id }
    });
    assert_eq!((state(&value), state(&block)), (State::Pending, State::Pending));
    until(|| *value.get() == 4 && *named.get() == "n7" && *block.get() == 11).await;
}

#[lithia::test]
async fn a_type_without_a_default_takes_init_where_the_block_waits() {
    let plain: SourceHandle<Meters> = node!({ emit { node: Meters(1) } });
    assert_eq!(*plain.get(), Meters(1));
    let waits: SourceHandle<Meters> = node!({ emit { node: async { Meters(2) } } }, { init: Meters(0) });
    assert_eq!(*waits.get(), Meters(0));
    until(|| *waits.get() == Meters(2)).await;
}

#[lithia::test]
async fn an_emit_is_agnostic_to_the_chroma_of_its_value_in_every_body() {
    let i: SourceHandle<u32> = node!(1);
    let source = node!((n: i32, m: i32) { emit { n: async { 5 }, m: async { 5 }.await }; });
    let marked = node!((n: i32, m: i32) async { emit { n: async { 5 }, m: async { 5 }.await }; });
    let derived = node!(|i| (n: i32, m: i32) { i.get(); emit { n: async { 5 } }; emit { m: async { 5 }.await }; });
    let moved = node!(move |i| (n: i32, m: i32) { i.get(); emit { m: 5 }; emit { n: async { 5 } }; });
    until(|| {
        [&source.n, &source.m, &marked.n, &marked.m].iter().all(|out: &&SourceHandle<i32>| *out.get() == 5)
            && [&derived.n, &derived.m, &moved.n, &moved.m].iter().all(|out: &&DerivedHandle<i32>| *out.get() == 5)
    })
    .await;
}

#[lithia::test]
async fn an_output_declared_as_a_future_keeps_one() {
    let host = node!((held: Ready<u32> { init: ready(0) }) { emit { held: ready(1) }; });
    assert_eq!(*host.held.node.state().get(), State::Ready);
    let held: Ready<u32> = (*host.held.get()).clone();
    assert_eq!(held.await, 1);
}

/// A value that can be awaited and is no future itself.
struct Request(u32);

impl IntoFuture for Request {
    type Output = u32;
    type IntoFuture = Ready<u32>;

    fn into_future(self) -> Ready<u32> {
        ready(self.0)
    }
}

#[lithia::test]
async fn whatever_await_takes_is_awaited() {
    let request: Request = Request(6);
    let node: SourceHandle<u32> = node!({ emit { node: request } });
    until(|| *node.get() == 6).await;
}

#[lithia::test]
async fn a_guard_held_across_an_emit_that_waits_for_nothing_is_no_error() {
    let numbers: Mutex<Vec<u32>> = Mutex::new(vec![1, 2]);
    let node: SourceHandle<u32> = node!({
        let held: std::sync::MutexGuard<'_, Vec<u32>> = numbers.lock().unwrap();
        emit { node: held[0] };
        emit { node: held[1] };
    });
    assert_eq!(*node.get(), 2);
}
