// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The root declaration of a source node, a block that emits its value, and emits of values that can be awaited: such a
//! value is handed to what it is for, by its type, and the body goes on; each name is a write of its own, and the latest
//! write of an output stands (spec §3.1, §3.6, §3.7).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::future::{Ready, pending, poll_fn, ready};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use lithia::testing::settled;
use lithia::{DerivedHandle, Failure, Setter, SourceHandle, State, StateReader, node};
use lithia_test::until;
use tokio::sync::Notify;

use crate::waiting_input::cuts;
use crate::waits_for_first_polls::{Gate, Hold, gate};

async fn load() -> u32 {
    tokio::task::yield_now().await;
    4
}

async fn doubled(n: u32) -> u32 {
    tokio::task::yield_now().await;
    n * 2
}

async fn name(of: u32) -> String {
    tokio::task::yield_now().await;
    format!("n{of}")
}

fn compute() -> u32 {
    3
}

/// A future that owns what it needs, built from a borrow.
fn length_of(text: &str) -> impl Future<Output = u32> + Send + use<> {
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
async fn a_block_goes_on_after_it_hands_a_value_over_and_borrows_throughout() {
    let text: String = String::from("abc");
    let ran: Rc<Cell<u32>> = Rc::default();
    let host = node!((length, letters) {
        ran.set(1);
        emit { length: length_of(&text) };
        ran.set(2);
        emit { letters: text.len() };
    });
    assert_eq!(ran.get(), 2, "the block has run");
    assert_eq!((*host.letters.get(), *host.letters.node.state().get()), (3, State::Ready));
    assert_eq!(*host.length.node.state().get(), State::Pending);
    assert_eq!(*host.node.state().get(), State::Ready, "the block has ended, and its value is `()`");
    until(|| *host.length.get() == 3 && *host.length.node.state().get() == State::Ready).await;
}

#[lithia::test]
async fn an_output_takes_its_latest_write_and_drops_what_it_awaited() {
    let node: SourceHandle<u32> = node!({
        emit { node: load() };
        emit { node: 1 };
    });
    assert_eq!((state(&node), *node.get()), (State::Ready, 1));
    settled(&node).await;
    assert_eq!(*node.get(), 1, "the load it no longer awaits never lands");
    // Of loads in a row, the last.
    let last: SourceHandle<u32> = node!({
        for n in 1..=3 {
            emit { node: doubled(n) };
        }
    });
    settled(&last).await;
    assert_eq!(*last.get(), 6);
}

#[lithia::test]
async fn an_await_makes_the_body_wait_where_an_emit_does_not() {
    let node: SourceHandle<u32> = node!({
        emit { node: load().await };
        emit { node: load().await + 1 };
    });
    assert_eq!(state(&node), State::Pending);
    until(|| *node.get() == 5).await;
}

#[lithia::test]
async fn a_write_stops_what_a_node_awaits() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opened: Arc<Notify> = gate.clone();
    let node: SourceHandle<u32> = node!({
        emit {
            node: async move {
                opened.notified().await;
                2
            },
        };
    });
    lithia::flush().await;
    node.set(9);
    gate.notify_one();
    settled(&node).await;
    assert_eq!((state(&node), *node.get()), (State::Ready, 9));
}

/// Loads for two outputs, each opened by its own gate, and the gates.
fn gated(value: u32) -> (Arc<Notify>, impl Future<Output = u32> + Send + use<>) {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opened: Arc<Notify> = gate.clone();
    (gate, async move {
        opened.notified().await;
        value
    })
}

#[lithia::test]
async fn each_value_of_an_emit_lands_when_it_is_there() {
    let ((open_a, a), (open_b, b)) = (gated(1), gated(2));
    let host = node!((a, b, c) { emit { a: a, b: b, c: 3u32 } });
    let states = || [&host.a, &host.b, &host.c].map(|out: &SourceHandle<u32>| (state(out), *out.get()));
    assert_eq!(states(), [(State::Pending, 0), (State::Pending, 0), (State::Ready, 3)]);
    open_a.notify_one();
    until(|| *host.a.get() == 1).await;
    until(|| states() == [(State::Ready, 1), (State::Pending, 0), (State::Ready, 3)]).await;
    open_b.notify_one();
    until(|| *host.b.get() == 2).await;
    until(|| states() == [(State::Ready, 1), (State::Ready, 2), (State::Ready, 3)]).await;
}

#[lithia::test]
async fn a_write_from_outside_drops_what_that_output_awaits_and_no_other() {
    let ((open_a, a), (open_b, b)) = (gated(1), gated(2));
    let dropped: Arc<AtomicU32> = Arc::default();
    let held: CountsDrop = CountsDrop(dropped.clone());
    let host = node!((a, b) {
        let a = async move { let _held: CountsDrop = held; a.await };
        emit { a: a, b: b }
    });
    lithia::flush().await;
    host.a.set(99);
    lithia::flush().await;
    assert_eq!(state(&host.a), State::Ready);
    until(|| dropped.load(Ordering::SeqCst) == 1).await;
    assert_eq!(state(&host.b), State::Pending);
    open_a.notify_one();
    open_b.notify_one();
    until(|| *host.b.get() == 2).await;
    settled(&host).await;
    assert_eq!((*host.a.get(), *host.b.get()), (99, 2));
}

#[lithia::test]
async fn a_value_that_fails_to_arrive_fails_its_output_alone() {
    let (open_a, a) = gated(1);
    let host = node!((a, b) {
        emit { a: a, b: async { if std::hint::black_box(true) { panic!("no b today") } else { 2u32 } } }
    });
    until(|| state(&host.b) == State::Failed).await;
    let why: Option<Arc<Failure>> = (*host.b.node.error().get()).clone();
    assert!(why.is_some_and(|why: Arc<Failure>| why.to_string().contains("no b today")));
    assert_eq!(state(&host.a), State::Pending);
    open_a.notify_one();
    until(|| *host.a.get() == 1).await;
    until(|| (state(&host.a), state(&host.b)) == (State::Ready, State::Failed)).await;
    host.b.set(5);
    lithia::flush().await;
    assert_eq!((state(&host.b), *host.b.get()), (State::Ready, 5), "a write clears it");
}

#[lithia::test]
async fn a_value_equal_to_the_default_ends_an_outputs_pending() {
    let host = node!((a) { emit { a: async { 0u32 } } });
    assert_eq!(state(&host.a), State::Pending);
    until(|| state(&host.a) == State::Ready).await;
}

#[lithia::test]
async fn what_an_output_awaits_goes_on_through_a_rerun_that_emits_nothing_to_it() {
    let n: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let dropped: Arc<AtomicU32> = Arc::default();
    let host = node!(|n| (slow, seen) {
        emit { seen: *n.get() };
        if *n.get() == 1 {
            let (opened, held): (Arc<Notify>, CountsDrop) = (Arc::clone(gate), CountsDrop(Arc::clone(dropped)));
            emit { slow: async move { let _held: CountsDrop = held; opened.notified().await; 7u32 } };
        }
    });
    until(|| *host.seen.get() == 1).await;
    assert_eq!(*host.slow.node.state().get(), State::Pending);
    n.set(2);
    until(|| *host.seen.get() == 2).await;
    lithia::flush().await;
    assert_eq!((shown(&host.slow), dropped.load(Ordering::SeqCst)), (State::Pending, 0));
    gate.notify_one();
    until(|| (shown(&host.slow), *host.slow.get()) == (State::Ready, 7)).await;
}

/// Counts the drops of what a future owns.
#[derive(Debug)]
struct CountsDrop(Arc<AtomicU32>);

impl Drop for CountsDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[lithia::test]
async fn a_nodes_own_wait_is_not_its_outputs() {
    let (open, own) = gated(7);
    let host = node!((there: u32) { emit { node: own, there: 1 } });
    assert_eq!(*host.node.state().get(), State::Pending);
    assert_eq!((state(&host.there), *host.there.get()), (State::Ready, 1));
    lithia::flush().await;
    assert_eq!(*host.node.state().get(), State::Pending);
    assert_eq!(state(&host.there), State::Ready);
    open.notify_one();
    until(|| *host.node.get() == 7).await;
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
async fn an_async_block_goes_on_while_an_output_awaits() {
    let (open, slow) = gated(4);
    let host = node!((slow, quick) async move {
        emit { slow: slow };
        emit { quick: load().await };
    });
    until(|| *host.quick.get() == 4).await;
    until(|| (state(&host.slow), state(&host.quick)) == (State::Pending, State::Ready)).await;
    open.notify_one();
    until(|| *host.slow.get() == 4).await;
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
    let handed: SourceHandle<u32> = node!({
        (1..=3).for_each(|n: u32| emit { node: doubled(n) });
    });
    until(|| *handed.get() == 6).await;
    let nested: SourceHandle<u32> = node!(async {
        let inner = async { emit { node: load() } };
        inner.await;
    });
    until(|| *nested.get() == 4).await;
}

/// A load's code that emits outlives the body that hands it over, and needs no `move` for that (spec §3.6).
#[lithia::test]
async fn an_async_block_that_is_a_value_emits_without_move() {
    let store = node!((a: u32, b: u32, c) {
        emit {
            a: async {
                let loaded: u32 = load().await;
                emit { b: loaded + 1 };
                // A load of a load's.
                emit { c: async { emit { b: load().await + 2 }; load().await + 4 } };
                loaded
            }
        }
    });
    until(|| (*store.a.get(), *store.b.get(), *store.c.get()) == (4, 6, 8)).await;
    let seen: SourceHandle<u32> = node!(1);
    let derived = node!(|seen| (double: u32) {
        let seen: u32 = *seen.get();
        // What its own code borrows is the block's to `move`.
        async move {
            emit { double: doubled(seen) };
            load().await + seen
        }
    });
    until(|| (*derived.node.get(), *derived.double.get()) == (5, 2)).await;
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

/// A value that starts with braces and goes on after them is one value, whatever form holds it (spec §3.1).
#[lithia::test]
async fn a_value_may_start_with_braces_and_go_on() {
    let id: u32 = 7;
    let held: SourceHandle<u32> = node!({ 1u32 } + 2);
    let value: SourceHandle<u32> = node!(
        match id {
            7 => 1u32,
            _ => 0,
        } + 2
    );
    let waits: SourceHandle<u32> = node!(
        match *id {
            7 => 1u32,
            _ => 0,
        } + load().await
    );
    let body: DerivedHandle<u32> = node!(|held| match *held.get() {
        3 => 5u32,
        _ => 0,
    } + 2);
    let body_waits: DerivedHandle<u32> = node!(|held| { *held.get() } + load().await);
    let store = node!(field: |held| { *held.get() } * 2 { no_equals }, value: if id > 1 { 3u32 } else { 0 } - 1);
    lithia::flush().await;
    assert_eq!((*held.get(), *value.get(), *body.get()), (3, 3, 7));
    assert_eq!((*store.field.get(), *store.value.get()), (6, 2));
    until(|| *waits.get() == 5 && *body_waits.get() == 7).await;
}

/// A `break` with a value to a label of the value's own block stays in the value (spec §3.1).
#[lithia::test]
async fn a_break_out_of_the_values_own_block_stays_in_it() {
    let id: u32 = 7;
    let held: SourceHandle<u32> = node!('found: {
        if id > 3 {
            break 'found 6;
        }
        1
    });
    let waits: SourceHandle<u32> = node!('found: {
        let loaded: u32 = load().await;
        if loaded > 3 {
            break 'found loaded;
        }
        1
    });
    assert_eq!(*held.get(), 6);
    until(|| *waits.get() == 4).await;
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
    let host = node!((held: Ready<u32>) { emit { held: ready(1) }; });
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

#[lithia::test]
async fn a_write_to_a_host_nodes_own_value_leaves_what_its_outputs_await() {
    let (open, a) = gated(1);
    let host = node!((a, there) { emit { there: 5u32 }; emit { a: a }; });
    lithia::flush().await;
    assert_eq!(state(&host.a), State::Pending);
    host.node.set(());
    lithia::flush().await;
    assert_eq!(state(&host.a), State::Pending);
    open.notify_one();
    until(|| (state(&host.a), *host.a.get(), *host.there.get()) == (State::Ready, 1, 5)).await;
}

#[lithia::test]
async fn readers_of_an_output_run_as_its_value_arrives_and_as_its_state_changes() {
    let n: SourceHandle<u32> = node!(1);
    let gates: Arc<Vec<Notify>> = Arc::new((0..3).map(|_: u32| Notify::new()).collect());
    let host = node!(|n| (slow: u32, quick: u32) {
        let (n, gates): (u32, Arc<Vec<Notify>>) = (*n.get(), Arc::clone(gates));
        emit { slow: async move { gates[n as usize].notified().await; 7 }, quick: n };
    });
    let values: Arc<Mutex<Vec<u32>>> = Arc::default();
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let _value: DerivedHandle<()> = node!(|host.slow as slow| values.lock().unwrap().push(*slow.get()));
    let _state: DerivedHandle<()> = node!(|host.slow.node.state() as state| states.lock().unwrap().push(*state.get()));
    until(|| *host.quick.get() == 1).await;
    lithia::flush().await;
    gates[1].notify_one();
    until(|| values.lock().unwrap().contains(&7)).await;
    until(|| states.lock().unwrap().last() == Some(&State::Ready)).await;
    // Awaited anew, it is `Pending` with the value it had, and an equal one ends that too.
    n.set(2);
    until(|| states.lock().unwrap().last() == Some(&State::Pending)).await;
    assert_eq!(*host.slow.get(), 7);
    gates[2].notify_one();
    until(|| states.lock().unwrap().last() == Some(&State::Ready)).await;
    lithia::flush().await;
    assert_eq!(
        values.lock().unwrap().iter().filter(|value: &&u32| **value == 7).count(),
        1,
        "an equal value reruns none"
    );
}

#[lithia::test]
async fn an_equal_write_from_outside_ends_an_outputs_wait_and_reruns_no_reader() {
    let dropped: Arc<AtomicU32> = Arc::default();
    let held: CountsDrop = CountsDrop(dropped.clone());
    let a = async move {
        let _held: CountsDrop = held;
        pending::<u32>().await
    };
    let host = node!((a: u32) { emit { a: 0 }; emit { a: a }; });
    let runs: Arc<AtomicU32> = Arc::default();
    let _value: DerivedHandle<()> = node!(|host.a| {
        let _ = host.a.get();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    let states: Arc<Mutex<Vec<State>>> = Arc::default();
    let _state: DerivedHandle<()> = node!(|host.a.node.state() as state| states.lock().unwrap().push(*state.get()));
    until(|| states.lock().unwrap().last() == Some(&State::Pending)).await;
    host.a.set(0);
    lithia::flush().await;
    assert_eq!(state(&host.a), State::Ready);
    until(|| states.lock().unwrap().last() == Some(&State::Ready)).await;
    until(|| dropped.load(Ordering::SeqCst) == 1).await;
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

/// A node's own load that fails shows at once, whatever its outputs still await, and leaves them (spec §3.7 rule 5).
#[lithia::test]
async fn a_nodes_own_failed_load_shows_at_once_and_leaves_its_outputs() {
    let (open, slow) = gated(4);
    let host = node!((slow: u32, there: u32) {
        emit { node: async { if std::hint::black_box(true) { panic!("no value") } else { 1u32 } }, slow: slow, there: 5 };
    });
    until(|| *host.node.state().get() == State::Failed).await;
    assert_eq!((state(&host.slow), state(&host.there)), (State::Pending, State::Ready));
    assert!(host.slow.node.error().get().is_none() && host.node.error().get().is_some());
    open.notify_one();
    until(|| *host.slow.get() == 4).await;
    settled(&host).await;
    assert_eq!((state(&host.slow), state(&host.there)), (State::Ready, State::Ready));
    assert_eq!(*host.node.state().get(), State::Failed);
}

/// An output shows what was last written to it, whatever its body does since: `Pending` before its first value alone, and
/// one whose load failed fails until the next write (spec §3.7 rule 5).
#[lithia::test]
async fn a_run_leaves_an_outputs_state_as_it_is_until_it_emits_it() {
    let n: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let host = node!(|n| (seen: u32, odd: u32) {
        let n: u32 = *n.get();
        emit { seen: n };
        gate.notified().await;
        if n % 2 == 1 {
            emit { odd: async move { assert!(n != 3, "three"); n } };
        }
    });
    let shown = || (*host.seen.node.state().get(), *host.odd.node.state().get(), *host.odd.get());
    let mut before: (State, u32) = (State::Pending, 0);
    for (value, ended) in
        [(1, (State::Ready, 1)), (3, (State::Failed, 1)), (4, (State::Failed, 1)), (5, (State::Ready, 5))]
    {
        n.set(value);
        lithia::flush().await;
        until(|| *host.seen.get() == value).await;
        lithia::flush().await;
        assert_eq!(shown(), (State::Ready, before.0, before.1), "run {value} awaits something");
        gate.notify_one();
        settled(&host).await;
        lithia::flush().await;
        assert_eq!(shown(), (State::Ready, ended.0, ended.1), "run {value} has ended");
        before = ended;
    }
}

/// A child's resilience looks at what the child depends on: an output that failed alone fails the children that read it,
/// and none that read another, or the host-node (spec §3.7 rule 7, §9.2).
#[lithia::test]
async fn an_output_that_failed_alone_fails_the_children_that_depend_on_it() {
    let host = node!((bad: u32, good: u32) {
        emit { bad: async { if std::hint::black_box(true) { panic!("no value") } else { 1u32 } }, good: 5 };
        9u32
    });
    let of_bad: DerivedHandle<u32> = node!(|host.bad| *host.bad.get() + 1, { resilience: NONE });
    let of_good: DerivedHandle<u32> = node!(|host.good| *host.good.get() + 1, { resilience: NONE });
    let of_host: DerivedHandle<u32> = node!(|host| *host.node.get() + 1, { resilience: NONE });
    let of_all: DerivedHandle<u32> = node!(|host.bad, host.good, host| *host.bad.get() + *host.good.get() + *host.node.get(), { resilience: PARTIAL });
    until(|| state(&host.bad) == State::Failed).await;
    settled(&host).await;
    lithia::flush().await;
    assert_eq!(*of_bad.node.state().get(), State::Failed);
    let causes: Option<Arc<Failure>> = (*of_bad.node.error().get()).clone();
    assert!(causes.is_some_and(|failure: Arc<Failure>| failure.causes[0].message.contains("no value")));
    assert_eq!((*of_good.get(), *of_good.node.state().get()), (6, State::Ready));
    assert_eq!((*of_host.get(), *of_host.node.state().get()), (10, State::Ready));
    assert_eq!((*of_all.get(), *of_all.node.state().get()), (14, State::Ready), "one of three parents failed");
    host.bad.set(3);
    lithia::flush().await;
    assert_eq!((*of_bad.get(), *of_bad.node.state().get()), (4, State::Ready), "it recovers with its parent");
}

/// How the block of a source node feeds it.
#[derive(Clone, Copy, Debug)]
enum FedBy {
    /// It returns a future, which the node awaits.
    Returned,
    /// It emits one.
    Emitted,
    /// Its run is under way, and would emit a value.
    ItsRun,
}

/// Equal or not, a write from outside is the latest write: it stops the block that feeds its node, and drops its loads
/// (spec §3.7 rule 4, §7.3 item 5).
#[lithia::test]
async fn an_equal_write_from_outside_stops_what_feeds_its_node() {
    for fed_by in [FedBy::Returned, FedBy::Emitted, FedBy::ItsRun] {
        let dropped: Arc<AtomicU32> = Arc::default();
        let value: CountsDrop = CountsDrop(dropped.clone());
        let never = async move {
            let _held: CountsDrop = value;
            pending::<u32>().await
        };
        let node: SourceHandle<u32> = match fed_by {
            FedBy::Returned => node!(never),
            FedBy::Emitted => node!({ emit { node: never } }),
            FedBy::ItsRun => node!(async move {
                let value: u32 = never.await;
                emit { node: value };
            }),
        };
        lithia::flush().await;
        node.set(0);
        until(|| dropped.load(Ordering::SeqCst) == 1).await;
        settled(&node).await;
        assert_eq!((state(&node), *node.get()), (State::Ready, 0), "{fed_by:?}");
    }
}

/// A disposed node drops the futures it awaits, whoever brought them: a run that has ended, or `load`; an output's is its
/// own, and goes with the output (spec §3.7, §10.4).
#[lithia::test]
async fn a_disposed_node_drops_the_futures_it_awaits() {
    let dropped: Arc<AtomicU32> = Arc::default();
    let drops: Arc<AtomicU32> = dropped.clone();
    let never = move || {
        let value: CountsDrop = CountsDrop(drops.clone());
        async move {
            let _held: CountsDrop = value;
            pending::<u32>().await
        }
    };
    let n: SourceHandle<u32> = node!(1);
    let written: SourceHandle<u32> = node!(0);
    written.load(never());
    let derived = node!(|n| (a: u32) {
        let _ = n.get();
        emit { node: never(), a: never() }
    });
    lithia::flush().await;
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    lithia::dispose(&derived.node);
    until(|| dropped.load(Ordering::SeqCst) == 1).await;
    assert_eq!(*derived.a.node.state().get(), State::Pending);
    lithia::dispose(&derived.a);
    until(|| dropped.load(Ordering::SeqCst) == 2).await;
    lithia::dispose(&written);
    until(|| dropped.load(Ordering::SeqCst) == 3).await;
}

/// Gives `value` once its task has been polled `polls` times.
async fn after_polls(polls: u32, value: u32) -> u32 {
    for _ in 0..polls {
        tokio::task::yield_now().await;
    }
    value
}

/// Input that comes faster than loads finish drops none for good: the load that took over from a dropped one is let land,
/// and the newest waits beside it. What needs no wait is never behind (spec §3.7, §8, Case BS).
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_node_whose_input_outpaces_its_loads_still_lands_values() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (slow: u32, seen: u32) {
        emit { seen: *n.get(), slow: after_polls(8, *n.get()) };
        after_polls(8, *n.get())
    });
    let mut landed: Vec<(u32, u32)> = Vec::new();
    for value in 2..400 {
        n.set(value);
        tokio::task::yield_now().await;
        landed.push((*host.slow.get(), *host.node.get()));
    }
    landed.dedup();
    assert!(landed.len() > 5, "values land while the input goes on: {landed:?}");
    settled(&host).await;
    assert_eq!((*host.slow.get(), *host.node.get(), *host.seen.get()), (399, 399, 399), "and the last of all");
}

fn shown(node: &DerivedHandle<u32>) -> State {
    *node.node.state().get()
}

/// Gates and marks for the loads of runs, each named by its input.
#[derive(Default)]
struct LoadsByInput {
    gates: Mutex<BTreeMap<u32, Arc<Notify>>>,
    started: Mutex<Vec<u32>>,
    dropped: Mutex<Vec<u32>>,
}

/// Notes the drop of the load for its input.
struct NotesDrop(Arc<LoadsByInput>, u32);

impl Drop for NotesDrop {
    fn drop(&mut self) {
        self.0.dropped.lock().unwrap().push(self.1);
    }
}

impl LoadsByInput {
    fn gate(&self, input: u32) -> Arc<Notify> {
        self.gates.lock().unwrap().entry(input).or_default().clone()
    }

    /// A load that gives `input` once its gate opens.
    fn load(self: &Arc<Self>, input: u32) -> impl Future<Output = u32> + Send + use<> {
        let (loads, gate, held): (Arc<LoadsByInput>, Arc<Notify>, NotesDrop) =
            (self.clone(), self.gate(input), NotesDrop(self.clone(), input));
        async move {
            let _held: NotesDrop = held;
            loads.started.lock().unwrap().push(input);
            gate.notified().await;
            input
        }
    }

    fn started(&self) -> Vec<u32> {
        self.started.lock().unwrap().clone()
    }

    fn dropped(&self) -> Vec<u32> {
        self.dropped.lock().unwrap().clone()
    }

    /// Whether those for `inputs` were dropped, in whatever order.
    fn have_dropped(&self, inputs: &[u32]) -> bool {
        let dropped: Vec<u32> = self.dropped();
        inputs.iter().all(|input: &u32| dropped.contains(input))
    }
}

/// Of the loads that reruns hand over for one output, the first that took over from a dropped one lands, and then the
/// newest of those that came meanwhile: the output is `Pending` till then, and the body waits for none (spec §3.7, §8).
#[lithia::test]
async fn a_load_that_took_over_from_a_dropped_one_lands_and_the_newest_waits_for_it() {
    let n: SourceHandle<u32> = node!(1);
    let loads: Arc<LoadsByInput> = Arc::default();
    let host = node!(|n| (slow: u32, seen: u32) { emit { seen: *n.get(), slow: loads.load(*n.get()) } });
    until(|| loads.started() == [1]).await;
    for value in 2..=5 {
        n.set(value);
        until(|| *host.seen.get() == value).await;
        until(|| loads.started().last() == Some(&2)).await;
    }
    until(|| loads.dropped() == [1, 3, 4]).await;
    until(|| (shown(&host.slow), *host.slow.get(), shown(&host.seen)) == (State::Pending, 0, State::Ready)).await;
    loads.gate(2).notify_one();
    until(|| *host.slow.get() == 2).await;
    until(|| loads.started() == [1, 2, 5]).await;
    lithia::flush().await;
    assert_eq!(shown(&host.slow), State::Pending, "the newest is still to come");
    // It took over from none, so the next run's drops it.
    n.set(6);
    until(|| loads.started() == [1, 2, 5, 6]).await;
    loads.gate(6).notify_one();
    settled(&host).await;
    assert_eq!((shown(&host.slow), *host.slow.get()), (State::Ready, 6));
    // The task of a load that was dropped ends in its own time, at times after the next has landed.
    until(|| loads.have_dropped(&[1, 2, 3, 4, 5, 6])).await;
}

/// What a run does with the output in place of a load.
#[derive(Clone, Copy, Debug, PartialEq)]
enum InPlaceOfALoad {
    EmitsAValue,
    EndsWithoutAnEmit,
}

/// A load is let land before a newer run's load alone: a value that is there drops both at once, where a run that ends
/// without emitting the output leaves both to land (spec §3.7).
#[lithia::test]
async fn a_value_drops_the_load_let_land_and_the_one_that_waits_and_a_run_without_an_emit_neither() {
    for act in [InPlaceOfALoad::EmitsAValue, InPlaceOfALoad::EndsWithoutAnEmit] {
        let n: SourceHandle<u32> = node!(1);
        let loads: Arc<LoadsByInput> = Arc::default();
        let host = node!(|n| (slow: u32, seen: u32) {
            emit { seen: *n.get() };
            if *n.get() <= 3 {
                emit { slow: loads.load(*n.get()) };
            } else if *act == InPlaceOfALoad::EmitsAValue {
                emit { slow: 9 };
            }
        });
        until(|| loads.started() == [1]).await;
        n.set(2);
        until(|| loads.started() == [1, 2]).await;
        n.set(3);
        until(|| *host.seen.get() == 3).await;
        until(|| shown(&host.slow) == State::Pending).await;
        n.set(4);
        until(|| *host.seen.get() == 4).await;
        lithia::flush().await;
        if act == InPlaceOfALoad::EmitsAValue {
            until(|| loads.dropped().len() == 3).await;
            settled(&host).await;
            assert_eq!((shown(&host.slow), *host.slow.get()), (State::Ready, 9));
            assert_eq!(loads.started(), [1, 2], "the one that waited never starts");
        } else {
            assert_eq!((shown(&host.slow), loads.have_dropped(&[2])), (State::Pending, false));
            loads.gate(2).notify_one();
            until(|| *host.slow.get() == 2 && loads.started() == [1, 2, 3]).await;
            loads.gate(3).notify_one();
            until(|| (shown(&host.slow), *host.slow.get()) == (State::Ready, 3)).await;
        }
    }
}

/// The loads its runs handed over for the node's own value go as a run ends without giving it one, or panics: that value
/// is the body's to give (spec §3.4, §3.7 rule 5, §9.1).
#[lithia::test]
async fn a_run_that_ends_without_the_own_value_drops_the_loads_of_the_runs_before() {
    for panics in [false, true] {
        let n: SourceHandle<u32> = node!(1);
        let loads: Arc<LoadsByInput> = Arc::default();
        let host = node!(|n| (seen: u32) {
            emit { seen: *n.get() };
            if *n.get() <= 2 {
                emit { node: loads.load(*n.get()) };
            } else {
                assert!(!panics, "refused");
            }
        });
        until(|| loads.started() == [1]).await;
        // It takes over, so it is let land before a newer run's.
        n.set(2);
        until(|| loads.started() == [1, 2]).await;
        n.set(3);
        until(|| loads.have_dropped(&[1, 2])).await;
        settled(&host).await;
        let state: State = if panics { State::Failed } else { State::Ready };
        assert_eq!((*host.seen.get(), *host.node.state().get(), *host.node.get()), (3, state, 0), "panics: {panics}");
    }
}

/// A body that goes on for good hands its loads over all the same: a rerun waits for none of them (spec §7.3 item 4).
#[lithia::test]
async fn a_body_that_never_ends_is_superseded_while_its_loads_are_under_way() {
    let n: SourceHandle<u32> = node!(1);
    let loads: Arc<LoadsByInput> = Arc::default();
    let runs: Arc<Mutex<Vec<u32>>> = Arc::default();
    let host = node!(async |n| (first: u32, beats: u32) {
        let n: u32 = *n.get();
        runs.lock().unwrap().push(n);
        emit { first: loads.load(n) };
        for beat in 0u32.. {
            tokio::task::yield_now().await;
            emit { beats: beat };
        }
    });
    let ran = || runs.lock().unwrap().clone();
    until(|| loads.started() == [1]).await;
    n.set(2);
    until(|| loads.started() == [1, 2]).await;
    n.set(3);
    until(|| ran() == [1, 2, 3]).await;
    assert_eq!(*host.first.get(), 0);
    loads.gate(2).notify_one();
    until(|| *host.first.get() == 2).await;
    loads.gate(3).notify_one();
    until(|| *host.first.get() == 3).await;
}

/// A panic of the body fails its node, and an output whose `resilience` says so until the next run starts; what the body
/// handed over still lands in each (spec §9.1, §9.2).
#[lithia::test]
async fn a_panic_of_the_body_fails_the_outputs_that_do_not_withstand_it_and_leaves_their_loads() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let loads: Arc<LoadsByInput> = Arc::default();
    let n: SourceHandle<u32> = node!(1);
    let host = node!(async |n| (landed: u32 { resilience: NONE }, awaited: u32 { resilience: NONE }, plain: u32, lasting: u32) {
        let n: u32 = *n.get();
        if n != 2 {
            emit { landed: async { 5 }, awaited: loads.load(n), plain: 6, lasting: loads.load(n + 10) };
        }
        gate.notified().await;
        assert!(n != 1, "one");
        n
    });
    until(|| *host.landed.get() == 5 && loads.started().len() == 2).await;
    until(|| (shown(&host.landed), shown(&host.plain)) == (State::Ready, State::Ready)).await;
    gate.notify_one();
    let states = || (*host.node.state().get(), [&host.landed, &host.awaited, &host.plain, &host.lasting].map(shown));
    let (failed, ready, pending): (State, State, State) = (State::Failed, State::Ready, State::Pending);
    until(|| states() == (failed, [failed, failed, ready, pending])).await;
    assert_eq!((*host.landed.get(), *host.plain.get()), (5, 6), "with the values they had");
    loads.gate(1).notify_one();
    loads.gate(11).notify_one();
    until(|| (*host.awaited.get(), *host.lasting.get()) == (1, 11)).await;
    settled(&host).await;
    assert_eq!(states(), (failed, [failed, failed, ready, ready]));
    gate.notify_one();
    n.set(2);
    until(|| *host.node.get() == 2).await;
    settled(&host).await;
    assert_eq!(states(), (ready, [ready, ready, ready, ready]));
    gate.notify_one();
    n.set(3);
    loads.gate(3).notify_one();
    until(|| *host.node.get() == 3 && *host.awaited.get() == 3).await;
    until(|| states() == (ready, [ready, ready, ready, pending])).await;
}

/// Holds a run within one poll, on a worker thread, until it is let go.
#[derive(Default)]
struct HeldInItsPoll {
    entered: AtomicBool,
    let_go: AtomicBool,
}

impl HeldInItsPoll {
    /// Gives up once a failed test won't let it go any more, or its runtime would wait for this thread for ever.
    fn hold(&self) {
        let since: Instant = Instant::now();
        self.entered.store(true, Ordering::SeqCst);
        while !self.let_go.load(Ordering::SeqCst) {
            assert!(since.elapsed() < Duration::from_secs(120), "never let go of");
            std::thread::yield_now();
        }
    }

    async fn entered(&self) {
        until(|| self.entered.load(Ordering::SeqCst)).await;
    }

    fn let_go(&self) {
        self.let_go.store(true, Ordering::SeqCst);
    }

    /// Supersedes it: a flush propagates in its first poll what was written, and would wait for the run after.
    async fn superseded_by(&self, write: impl FnOnce()) {
        write();
        let mut flush = std::pin::pin!(lithia::flush());
        poll_fn(|cx: &mut Context<'_>| {
            assert!(flush.as_mut().poll(cx).is_pending(), "the run is held");
            Poll::Ready(())
        })
        .await;
    }
}

/// A run hands over the load that takes over from the first run's, is superseded, and panics, all in one poll: that is
/// nobody's failure, and the load goes on, with the newest waiting for it (spec §3.7, §8, §9.1).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_load_that_took_over_goes_on_though_its_superseded_run_panics() {
    let n: SourceHandle<u32> = node!(1);
    let loads: Arc<LoadsByInput> = Arc::default();
    let second: Arc<HeldInItsPoll> = Arc::default();
    let host = node!(|n| (slow: u32) {
        let n: u32 = *n.get();
        emit { slow: loads.load(n) };
        if n == 2 {
            second.hold();
            panic!("superseded");
        }
    });
    until(|| loads.started() == [1]).await;
    n.set(2);
    second.entered().await;
    second.superseded_by(|| n.set(3)).await;
    second.let_go();
    until(|| loads.started() == [1, 2]).await;
    loads.gate(2).notify_one();
    until(|| *host.slow.get() == 2).await;
    loads.gate(3).notify_one();
    settled(&host).await;
    assert_eq!((shown(&host.slow), *host.slow.get(), *host.node.state().get()), (State::Ready, 3, State::Ready));
    assert_eq!(loads.started(), [1, 2, 3]);
}

/// A run that a disposal stops in the poll in which it handed a load over leaves it to its output, which fails with the
/// host-node for good and shows what lands in it all the same, whether the run panics or returns (spec §3.7, §10.5).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_run_stopped_by_a_disposal_in_the_poll_that_handed_a_load_over_leaves_it_to_its_output() {
    for panics in [false, true] {
        let parent: SourceHandle<u32> = node!(1);
        let loads: Arc<LoadsByInput> = Arc::default();
        let second: Arc<HeldInItsPoll> = Arc::default();
        let host = node!(|parent| (slow: u32 { resilience: NONE }) {
            let input: u32 = *parent.get();
            emit { slow: loads.load(input) };
            if input == 2 {
                second.hold();
                assert!(!panics, "stopped");
            }
        }, { resilience: NONE });
        until(|| loads.started() == [1]).await;
        parent.set(2);
        second.entered().await;
        lithia::dispose(&host.node);
        second.let_go();
        loads.gate(1).notify_one();
        until(|| loads.started() == [1, 2]).await;
        loads.gate(2).notify_one();
        until(|| *host.slow.get() == 2).await;
        assert_eq!(shown(&host.slow), State::Failed, "panics: {panics}");
    }
}

/// A run whose load waits for the one let land panics: that one gives the node a value, which ends the failure, and as
/// the last run's is still to come the node is `Pending` for it (spec §3.6, §9.1).
#[lithia::test]
async fn a_failed_node_is_pending_once_a_load_gives_it_a_value_while_a_later_one_is_to_come() {
    let n: SourceHandle<u32> = node!(1);
    let loads: Arc<LoadsByInput> = Arc::default();
    let page: DerivedHandle<u32> = node!(|n| {
        let input: u32 = *n.get();
        emit { node: loads.load(input) };
        assert!(input != 3, "its own");
    });
    until(|| loads.started() == [1]).await;
    n.set(2);
    until(|| loads.started() == [1, 2]).await;
    n.set(3);
    until(|| shown(&page) == State::Failed).await;
    loads.gate(2).notify_one();
    until(|| *page.get() == 2).await;
    until(|| loads.started() == [1, 2, 3]).await;
    lithia::flush().await;
    assert_eq!((shown(&page), page.node.error().get().is_some()), (State::Pending, false));
    loads.gate(3).notify_one();
    settled(&page).await;
    assert_eq!((shown(&page), *page.get()), (State::Ready, 3));
}

/// A node without a value yet, whose parents recover before the first poll of a load handed over to it has ended, shows no
/// `Pending`: the load may have its value at once, as after a failure of its own (spec §7.6).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 3))]
async fn a_node_restored_before_its_loads_first_poll_has_ended_shows_no_pending() {
    for of_an_output in [false, true] {
        let parent: SourceHandle<u32> = node!(1);
        let handed_over: Arc<HeldInItsPoll> = Arc::default();
        let watched: Arc<Notify> = Arc::default();
        let host = node!(async |parent| (slow: u32 { resilience: NONE }) {
            let _: u32 = *parent.get();
            watched.notified().await;
            let at_once = async { 7 };
            if *of_an_output {
                emit { slow: at_once, node: 7 };
            } else {
                emit { node: at_once, slow: 7 };
            }
            // The load is polled once this poll of the body has ended.
            handed_over.hold();
        }, { resilience: NONE });
        let state: StateReader = if of_an_output { host.slow.node.state() } else { host.node.state() };
        let value = || if of_an_output { *host.slow.get() } else { *host.node.get() };
        let states: Arc<Mutex<Vec<State>>> = Arc::default();
        let _reader: DerivedHandle<()> = node!(|state| states.lock().unwrap().push(*state.get()));
        let parent_is_ready = node!(|parent.node.state() as state| *state.get() == State::Ready);
        until(|| states.lock().unwrap().last() == Some(&State::Pending)).await;
        watched.notify_one();
        handed_over.entered().await;
        parent.load(failing());
        until(|| *state.get() == State::Failed).await;
        until(|| states.lock().unwrap().last() == Some(&State::Failed) && !*parent_is_ready.get()).await;
        states.lock().unwrap().clear();
        // Equal to the value the run read, so the node is restored without another.
        parent.set(1);
        until(|| *parent_is_ready.get()).await;
        assert_eq!(*state.get(), State::Failed, "until the first poll says which, of an output: {of_an_output}");
        handed_over.let_go();
        until(|| *state.get() == State::Ready).await;
        settled(&host).await;
        assert_eq!((value(), &*states.lock().unwrap()), (7, &vec![State::Ready]), "of an output: {of_an_output}");
    }
}

/// A run whose node's parents fail in the poll in which it handed a load over goes on, and so does that load, which gives
/// the output its value; only a panic of the run brings another once the parents recover (spec §3.7, §9.2).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_load_handed_over_as_its_nodes_parents_failed_lands_and_stands_once_they_recover() {
    for panics in [false, true] {
        let parent: SourceHandle<u32> = node!(1);
        let loads: Arc<LoadsByInput> = Arc::default();
        let second: Arc<HeldInItsPoll> = Arc::default();
        let runs: Arc<AtomicU32> = Arc::default();
        let host = node!(|parent| (slow: u32 { resilience: NONE }) {
            let input: u32 = *parent.get();
            emit { slow: loads.load(input) };
            if runs.fetch_add(1, Ordering::SeqCst) == 1 {
                second.hold();
                assert!(!panics, "its own");
            }
        }, { resilience: NONE });
        let told_of_the_failure = node!(|parent.node.state() as state| *state.get() == State::Failed);
        until(|| loads.started() == [1]).await;
        parent.set(2);
        second.entered().await;
        // The parent's failure reaches all its children before any runs, so the node has it by then; the output's readers
        // hear of it as that run's first poll ends (spec §7.2, §7.3).
        parent.load(failing());
        until(|| *told_of_the_failure.get()).await;
        second.let_go();
        loads.gate(1).notify_one();
        until(|| loads.started() == [1, 2]).await;
        loads.gate(2).notify_one();
        until(|| *host.slow.get() == 2).await;
        settled(&host).await;
        assert_eq!(shown(&host.slow), State::Failed, "panics: {panics}");
        parent.set(2);
        if panics {
            until(|| loads.started() == [1, 2, 2]).await;
            loads.gate(2).notify_one();
        }
        until(|| shown(&host.slow) == State::Ready).await;
        settled(&host).await;
        assert_eq!((*host.slow.get(), runs.load(Ordering::SeqCst)), (2, 2 + u32::from(panics)), "panics: {panics}");
    }
}

/// A runtime that shuts down as a superseded run is within the poll that handed a load over drops that load, whether it
/// started or not, and the output fails, waiting for none (spec §11.3).
#[test]
fn a_runtime_that_shuts_down_in_the_poll_that_handed_a_load_over_fails_its_output() {
    for panics in [false, true] {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let loads: Arc<LoadsByInput> = Arc::default();
        let second: Arc<HeldInItsPoll> = Arc::default();
        let (_n, slow): (SourceHandle<u32>, DerivedHandle<u32>) = runtime.block_on(async {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (slow: u32) {
                let n: u32 = *n.get();
                emit { slow: loads.load(n) };
                if n == 2 {
                    second.hold();
                    assert!(!panics, "superseded");
                }
            });
            until(|| loads.started() == [1]).await;
            n.set(2);
            second.entered().await;
            second.superseded_by(|| n.set(3)).await;
            (n, host.slow.clone())
        });
        runtime.shutdown_background();
        second.let_go();
        while !loads.have_dropped(&[1, 2]) || shown(&slow) != State::Failed {
            std::thread::yield_now();
        }
    }
}

/// A load whose code hands the next one over and panics leaves that one under way, as a body that does leaves its own, and
/// the load of a newer run that waits starts once it has landed (spec §3.7, §8, §9.1).
#[lithia::test]
async fn a_load_that_panics_after_it_handed_the_next_over_leaves_the_output_to_the_newest() {
    let n: SourceHandle<u32> = node!(1);
    let loads: Arc<LoadsByInput> = Arc::default();
    let host = node!(|n| (slow: u32, seen: u32) {
        let n: u32 = *n.get();
        let loads: Arc<LoadsByInput> = loads.clone();
        emit { seen: n, slow: async move {
            let value: u32 = loads.load(n).await;
            if n == 2 {
                emit { slow: loads.load(20) };
                panic!("after it handed the next over");
            }
            value
        } };
    });
    until(|| loads.started() == [1]).await;
    n.set(2);
    until(|| loads.started() == [1, 2]).await;
    n.set(3);
    until(|| *host.seen.get() == 3).await;
    loads.gate(2).notify_one();
    until(|| loads.started() == [1, 2, 20]).await;
    loads.gate(20).notify_one();
    until(|| loads.started() == [1, 2, 20, 3]).await;
    assert_eq!((shown(&host.slow), *host.slow.get()), (State::Pending, 20));
    loads.gate(3).notify_one();
    settled(&host).await;
    assert_eq!((shown(&host.slow), *host.slow.get()), (State::Ready, 3));
}

/// A load whose code panics.
async fn failing() -> u32 {
    if std::hint::black_box(true) { panic!("alone") } else { 1 }
}

/// Parents that fail a node fail the outputs that do not withstand it, and each comes back with it: restored, where what
/// the last run gave still matches its inputs (spec §9.2).
#[lithia::test]
async fn outputs_that_fail_with_their_node_by_its_parents_are_restored_with_it() {
    let parent: SourceHandle<u32> = node!(1);
    let runs: Arc<AtomicU32> = Arc::default();
    let host = node!(|parent| (loaded: u32 { resilience: NONE }, plain: u32 { resilience: NONE }, lasting: u32) {
        runs.fetch_add(1, Ordering::SeqCst);
        emit { loaded: doubled(*parent.get()), plain: *parent.get(), lasting: 3 };
        5u32
    }, { resilience: NONE });
    let shown_by_all = || [*host.node.state().get(), shown(&host.loaded), shown(&host.plain)];
    settled(&host).await;
    until(|| shown_by_all() == [State::Ready; 3]).await;
    parent.load(failing());
    until(|| shown_by_all() == [State::Failed; 3]).await;
    lithia::flush().await;
    assert_eq!(shown(&host.lasting), State::Ready);
    parent.set(1);
    until(|| shown_by_all() == [State::Ready; 3]).await;
    settled(&host).await;
    assert_eq!((*host.node.get(), *host.loaded.get(), *host.plain.get()), (5, 2, 1));
    assert_eq!(runs.load(Ordering::SeqCst), 1, "nothing changed, so nothing reran");
}

/// A load that failed gave its node, or an output, no value of the inputs it ran on, so the node reruns once the parents
/// that failed it since recover, as one that panicked does (spec §9.2).
#[lithia::test]
async fn an_output_whose_load_had_failed_loads_again_once_the_parents_that_failed_its_node_recover() {
    for of_an_output in [false, true] {
        let parent: SourceHandle<u32> = node!(1);
        let fails: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
        let runs: Arc<AtomicU32> = Arc::default();
        let host = node!(|parent| (out: u32 { resilience: NONE }) {
            let run: u32 = runs.fetch_add(1, Ordering::SeqCst) + 1;
            let (fails, input): (bool, u32) = (fails.load(Ordering::SeqCst), *parent.get());
            let load = async move { if fails { failing().await } else { input * 10 + run } };
            let load: Pin<Box<dyn Future<Output = u32> + Send>> = Box::pin(load);
            let value: Pin<Box<dyn Future<Output = u32> + Send>> = Box::pin(ready(0));
            if *of_an_output { emit { out: load, node: value } } else { emit { out: value, node: load } }
        }, { resilience: NONE });
        let shown_by_both = || [*host.node.state().get(), shown(&host.out)];
        let by_the_load: [State; 2] = [if of_an_output { State::Ready } else { State::Failed }, State::Failed];
        until(|| shown_by_both() == by_the_load).await;
        settled(&host).await;
        fails.store(false, Ordering::SeqCst);
        parent.load(failing());
        let has_causes = |failure: &Option<Arc<Failure>>| -> bool {
            failure.as_ref().is_some_and(|failure: &Arc<Failure>| !failure.causes.is_empty())
        };
        until(|| has_causes(&host.node.error().get()) && has_causes(&host.out.node.error().get())).await;
        assert_eq!(shown_by_both(), [State::Failed; 2]);
        parent.set(1);
        until(|| shown_by_both() == [State::Ready; 2]).await;
        settled(&host).await;
        assert_eq!((*host.node.get(), *host.out.get()), if of_an_output { (0, 12) } else { (12, 0) });
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}

/// A parent that fails a node leaves its run to give every output its value, which stand once the parent recovers unchanged
/// (spec §9.2).
#[lithia::test]
async fn a_run_goes_on_for_its_outputs_as_a_parent_fails_its_node() {
    let (n, input): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(1));
    // Fails at 1, and recovers to an equal value.
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let (gate, runs): (Arc<Notify>, Arc<AtomicU32>) = Default::default();
    let host = node!(async |input, parent| (early: u32, late: u32 { resilience: NONE }) {
        let value: u32 = *input.get() + *parent.get();
        runs.fetch_add(1, Ordering::SeqCst);
        emit { early: value };
        gate.notified().await;
        emit { late: value };
        value
    }, { resilience: NONE });
    let values = || (*host.early.get(), *host.late.get(), *host.node.get());
    gate.notify_one();
    until(|| values() == (1, 1, 1)).await;
    settled(&host).await;
    input.set(2);
    until(|| *host.early.get() == 2).await;
    n.set(1);
    until(|| *host.node.state().get() == State::Failed).await;
    gate.notify_one();
    until(|| values() == (2, 2, 2)).await;
    settled(&host).await;
    assert_eq!(
        (*host.node.state().get(), shown(&host.early), shown(&host.late)),
        (State::Failed, State::Ready, State::Failed)
    );
    n.set(2);
    until(|| (*host.node.state().get(), shown(&host.late)) == (State::Ready, State::Ready)).await;
    settled(&host).await;
    assert_eq!((values(), runs.load(Ordering::SeqCst)), ((2, 2, 2), 2));
}

/// Parents that fail a node leave the load it awaits, for its own value or an output's, to land, and the value stands once
/// they recover unchanged (spec §9.2).
#[lithia::test]
async fn a_load_goes_on_as_its_nodes_parents_fail_it() {
    for of_an_output in [false, true] {
        let parent: SourceHandle<u32> = node!(1);
        let loads: Arc<LoadsByInput> = Arc::default();
        let host = node!(|parent| (slow: u32 { resilience: NONE }) {
            let load = loads.load(*parent.get());
            if *of_an_output { emit { slow: load, node: 1 } } else { emit { node: load, slow: 1 } }
        }, { resilience: NONE });
        until(|| loads.started() == [1]).await;
        parent.load(failing());
        let states = || [*host.node.state().get(), shown(&host.slow)];
        until(|| states() == [State::Failed; 2]).await;
        loads.gate(1).notify_one();
        until(|| (*host.node.get(), *host.slow.get()) == (1, 1)).await;
        settled(&host).await;
        assert_eq!(states(), [State::Failed; 2]);
        parent.set(1);
        until(|| states() == [State::Ready; 2]).await;
        settled(&host).await;
        assert_eq!(loads.started(), [1], "nothing changed, so nothing reran");
    }
}

/// A load carries the writers of the chain it was emitted on: a loop through one is cut, as when the body waits for the
/// value itself (spec §7.4).
#[lithia::test]
async fn a_loop_through_an_emitted_load_is_cut_as_one_through_an_await() {
    for load in [false, true] {
        let a: SourceHandle<u32> = node!(1);
        let runs: Arc<AtomicU32> = Arc::default();
        let next: DerivedHandle<u32> = if load {
            node!(|a| {
                emit { node: doubled(*a.get()) };
            })
        } else {
            node!(async |a| {
                emit { node: doubled(*a.get()).await };
            })
        };
        let to_a: Setter<u32> = a.setter();
        let writer: DerivedHandle<()> = node!(|next| {
            // Not the test's end: a loop that goes on is stopped here.
            assert!(runs.fetch_add(1, Ordering::SeqCst) < 50, "the loop goes on");
            to_a.set(*next.get() + 1);
        });
        settled(&next).await;
        settled(&writer).await;
        a.set(10);
        settled(&next).await;
        settled(&writer).await;
        assert_eq!((*next.get(), *writer.node.state().get()), (2 * *a.get(), State::Ready));
    }
}

/// The inputs, `next` and `a` that a loop through emitted loads ends with. The writer brings about the load for 3 while
/// the one for 2 is under way: it is handed over before that one lands if `waits`, else once the writer has read 2.
async fn ends_of_a_loop_through_loads(waits: bool) -> (Vec<u32>, u32, u32) {
    let (a, starts): (SourceHandle<u32>, SourceHandle<bool>) = (node!(1), node!(false));
    let loads: Arc<LoadsByInput> = Arc::default();
    let inputs: Arc<Mutex<Vec<u32>>> = Arc::default();
    let read: Arc<Mutex<Vec<u32>>> = Arc::default();
    let (held, third_run): (Hold, Gate) = gate();
    let next: DerivedHandle<u32> = node!(|a| {
        let input: u32 = *a.get();
        inputs.lock().unwrap().push(input);
        if input == 3 {
            held.hold();
        }
        let loads: Arc<LoadsByInput> = loads.clone();
        emit { node: async move { if input < 3 { loads.load(input).await } else { input } } };
    });
    let to_a: Setter<u32> = a.setter();
    let writer: DerivedHandle<()> = node!(|starts, next| {
        let next: u32 = *next.get();
        read.lock().unwrap().push(next);
        if *starts.get() {
            to_a.set(next.max(2) + 1);
        }
    });
    // The second run's load takes over from the first's.
    until(|| loads.started() == [1]).await;
    a.set(2);
    until(|| loads.started() == [1, 2]).await;
    starts.set(true);
    until(|| *inputs.lock().unwrap() == [1, 2, 3]).await;
    if waits {
        third_run.open();
        lithia::flush().await; // The third run has ended, and so handed its load over.
        loads.gate(2).notify_one();
    } else {
        loads.gate(2).notify_one();
        until(|| read.lock().unwrap().contains(&2)).await;
        third_run.open();
    }
    until(|| *next.get() >= 3).await;
    settled(&next).await;
    settled(&writer).await;
    let inputs: Vec<u32> = inputs.lock().unwrap().clone();
    (inputs, *next.get(), *a.get())
}

/// A loop through a load that waited is cut in the window the load before it lands in. The writer did not write there,
/// so its rerun writes `a` once more, and the loop ends a round later (spec §7.4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_loop_through_a_load_that_waited_is_cut_as_any_other() {
    assert_eq!(ends_of_a_loop_through_loads(true).await, (vec![1, 2, 3, 4], 4, 4));
}

/// A load handed over once the one before it has landed waits for none, and comes in the window the writer wrote `a` in:
/// the cut writer's rerun leaves `a` alone (spec §7.4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_loop_through_a_load_that_came_too_late_to_wait_is_cut_where_its_writer_wrote() {
    assert_eq!(ends_of_a_loop_through_loads(false).await, (vec![1, 2, 3], 3, 3));
}

/// `init` is what a node shows until its first value: taken where a block's value may come later, which its emits' types
/// and paths say (spec §3.2, §3.7 rule 5).
#[lithia::test]
async fn a_block_takes_init_where_its_value_may_come_later() {
    let (open, slow) = gated(4);
    let awaited: SourceHandle<u32> = node!({ emit { node: slow } }, { init: 7 });
    assert_eq!((state(&awaited), *awaited.get()), (State::Pending, 7));
    open.notify_one();
    until(|| (state(&awaited), *awaited.get()) == (State::Ready, 4)).await;
    for emits in [false, true] {
        let some_paths: SourceHandle<u32> = node!({ if emits { emit { node: 1 } } }, { init: 7 });
        assert_eq!((state(&some_paths), *some_paths.get()), (State::Ready, if emits { 1 } else { 7 }));
    }
    let (open, slow) = gated(4);
    let returned = node!((there: u32) { emit { there: 1 }; slow }, { init: 7 });
    assert_eq!((*returned.node.state().get(), *returned.node.get()), (State::Pending, 7));
    open.notify_one();
    until(|| *returned.node.get() == 4).await;
}

/// Two loads that wait for each other, holding their threads: whether each found the other under way.
#[derive(Default)]
struct Meeting {
    there: Mutex<u32>,
    came: std::sync::Condvar,
}

impl Meeting {
    /// Comes to the meeting, and waits until another has too; whether one did.
    fn both_come(&self) -> bool {
        let mut there: std::sync::MutexGuard<'_, u32> = self.there.lock().unwrap();
        *there += 1;
        self.came.notify_all();
        let patience: Duration = Duration::from_secs(20);
        let (there, _) = self.came.wait_timeout_while(there, patience, |there: &mut u32| *there < 2).unwrap();
        *there == 2
    }
}

/// Two loads of one emit, each in a task of its own: polled at once by two workers.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn the_loads_of_one_emit_run_in_parallel() {
    let left: Arc<Meeting> = Arc::default();
    let right: Arc<Meeting> = left.clone();
    let host = node!((left: bool, right: bool) {
        emit { left: async move { left.both_come() }, right: async move { right.both_come() } }
    });
    settled(&host).await;
    assert_eq!((*host.left.get(), *host.right.get()), (true, true));
}

/// Two loads of one name handed over in one poll: the later is the latest write, and the earlier, which never started,
/// goes with its future (spec §3.6).
#[lithia::test]
async fn of_two_loads_of_a_name_in_one_poll_the_later_lands() {
    let a: SourceHandle<u32> = node!(1);
    let derived: DerivedHandle<u32> = node!(|a| {
        emit { node: doubled(*a.get()) };
        emit { node: doubled(*a.get() + 1) };
    });
    let output = node!(|a| (x: u32) {
        emit { x: doubled(*a.get()) };
        emit { x: doubled(*a.get() + 1) };
    });
    let suspended = node!(async |a| (x: u32) {
        emit { x: doubled(*a.get()) };
        emit { x: doubled(*a.get() + 1) };
        tokio::task::yield_now().await;
    });
    let block = node!((x: u32) {
        emit { x: doubled(1) };
        emit { x: doubled(2) };
        tokio::task::yield_now().await;
    });
    settled(&a).await;
    settled(&block.x).await;
    assert_eq!((*derived.get(), *output.x.get(), *suspended.x.get(), *block.x.get()), (4, 4, 4, 4));
    a.set(5);
    settled(&a).await;
    assert_eq!((*derived.get(), *output.x.get(), *suspended.x.get()), (12, 12, 12));
}

/// What a block handed over in the call that made its node is replaced by a load from outside before the block's run
/// starts (spec §3.7 rule 4).
#[lithia::test]
async fn a_load_from_outside_drops_one_of_a_block_whose_run_has_not_started() {
    let page = node!((x: u32, y: u32) { emit { x: doubled(1), y: doubled(2) } });
    page.x.load(doubled(5));
    settled(&page.x).await;
    settled(&page.y).await;
    assert_eq!((*page.x.get(), *page.y.get()), (10, 4));
}

/// Whatever moment of a run's end the next input comes at, no step waits for itself and the last input's load lands.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_load_whose_input_keeps_changing_lands_the_last() {
    let a: SourceHandle<u32> = node!(0);
    let b: DerivedHandle<u32> = node!(|a| { emit { node: doubled(*a.get()) } });
    for n in 1..=2_000 {
        a.set(n);
        tokio::task::yield_now().await;
    }
    settled(&a).await;
    assert_eq!((*b.get(), shown(&b)), (4_000, State::Ready));
}

/// A load is a run of the node it is for: what its own code emits to that node is an item of it, as an async body's emit
/// is, and it goes on (spec §3.6).
#[lithia::test]
async fn what_a_loads_own_code_emits_to_its_node_does_not_drop_it() {
    let a: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opens: Arc<Notify> = gate.clone();
    let ended: Arc<AtomicU32> = Arc::default();
    let notes: Arc<AtomicU32> = ended.clone();
    let returned: DerivedHandle<u32> = node!(|a| {
        let (n, gate, held): (u32, Arc<Notify>, CountsDrop) = (*a.get(), gate.clone(), CountsDrop(notes.clone()));
        async move {
            let _held: CountsDrop = held;
            emit { node: n };
            gate.notified().await;
            n + 5
        }
    });
    lithia::flush().await; // the load's first poll
    assert_eq!((*returned.get(), shown(&returned)), (1, State::Ready), "an item, as the load goes on");
    opens.notify_one();
    until(|| ended.load(Ordering::SeqCst) == 1).await; // to its end, or dropped
    settled(&returned).await;
    assert_eq!((*returned.get(), shown(&returned)), (6, State::Ready));

    // An output's, one that ends without a value, and one that hands its node another load.
    let page = node!((x: u32, y: u32, z: u32) {
        emit {
            x: async move {
                emit { x: 1 };
                tokio::task::yield_now().await;
                emit { x: 2 };
                tokio::task::yield_now().await;
                3u32
            },
            y: async move {
                emit { y: doubled(4) };
                tokio::task::yield_now().await;
                tokio::task::yield_now().await;
                tokio::task::yield_now().await;
                9u32
            }
        };
        emit { z: 1u32 }
    });
    settled(&page.x).await;
    settled(&page.y).await;
    assert_eq!((*page.x.get(), *page.y.get(), *page.z.get()), (3, 9, 1));
    let handed: SourceHandle<u32> = node!({
        async move {
            emit { node: doubled(1) };
            tokio::task::yield_now().await;
            emit { node: doubled(2) };
        }
    });
    settled(&handed).await;
    assert_eq!((*handed.get(), state(&handed)), (4, State::Ready));
}

/// The body's own later emit replaces a load, whatever that load's code emitted before (spec §3.6).
#[lithia::test]
async fn a_later_emit_of_the_body_drops_a_load_that_has_emitted() {
    let dropped: Arc<AtomicU32> = Arc::default();
    let notes: Arc<AtomicU32> = dropped.clone();
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opens: Arc<Notify> = gate.clone();
    let page = node!((x: u32) {
        let held: CountsDrop = CountsDrop(notes.clone());
        emit { x: async move {
            let _held: CountsDrop = held;
            emit { x: 1 };
            pending::<u32>().await
        } };
        gate.notified().await;
        emit { x: 7 };
    });
    until(|| *page.x.get() == 1).await;
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    opens.notify_one();
    until(|| dropped.load(Ordering::SeqCst) == 1).await;
    assert_eq!((*page.x.get(), state(&page.x)), (7, State::Ready));
}

/// A load whose code emits for as long as it runs is let land no longer than an async body is: once it has emitted, the
/// next run's load takes its place (spec §7.3 item 4).
#[lithia::test]
async fn a_load_that_never_ends_gives_way_to_the_next_runs_once_it_has_emitted() {
    let a: SourceHandle<u32> = node!(0);
    let b: DerivedHandle<u32> = node!(|a| {
        let n: u32 = *a.get();
        async move {
            loop {
                tokio::task::yield_now().await;
                emit { node: n };
            }
        }
    });
    for n in 1..=5 {
        a.set(n);
        lithia::flush().await;
    }
    until(|| (*b.get(), shown(&b)) == (5, State::Ready)).await;
}

/// A load handed over by another's code, after the body has ended, shows `Pending` as any does (spec §3.7 rule 5).
#[lithia::test]
async fn a_load_handed_over_by_a_loads_code_shows_pending() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opens: Arc<Notify> = gate.clone();
    let page = node!((x: u32) {
        emit { x: 1 };
        emit { node: async move {
            tokio::task::yield_now().await;
            emit { x: async move { gate.notified().await; 2u32 } };
            5u32
        } }
    });
    until(|| *page.node.get() == 5).await;
    until(|| (*page.x.get(), state(&page.x)) == (1, State::Pending)).await;
    opens.notify_one();
    until(|| (*page.x.get(), state(&page.x)) == (2, State::Ready)).await;
}

/// A node a load's code creates is the run's that handed the load over, while no newer run has started; once one has, a
/// handle alone holds it, as a node whose creator was disposed (spec §10.1, Generations).
#[lithia::test]
async fn what_a_load_creates_once_a_newer_run_has_started_belongs_to_no_run() {
    let (a, probe): (SourceHandle<usize>, SourceHandle<u32>) = (node!(1), node!(0));
    let hits: Arc<AtomicU32> = Arc::default();
    let counts: Arc<AtomicU32> = hits.clone();
    let gates: Arc<[Notify; 4]> = Arc::default();
    let opens: Arc<[Notify; 4]> = gates.clone();
    let b: DerivedHandle<usize> = node!(|a| {
        let (n, gates, counts): (usize, Arc<[Notify; 4]>, Arc<AtomicU32>) = (*a.get(), gates.clone(), counts.clone());
        let probe: SourceHandle<u32> = probe.clone();
        emit {
            node: async move {
                gates[n].notified().await;
                node!(|probe| {
                    let _: u32 = *probe.get();
                    counts.fetch_add(1, Ordering::SeqCst);
                });
                n
            },
        };
    });
    lithia::flush().await;
    // The second run's load is let land, as it took over from the first's; the third's waits for it.
    for n in [2, 3] {
        a.set(n);
        lithia::flush().await;
    }
    opens[2].notify_one();
    until(|| *b.get() == 2).await;
    probe.set(1);
    settled(&probe).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "created for a run that is over");
    opens[3].notify_one();
    until(|| *b.get() == 3).await;
    settled(&a).await;
    assert_eq!(hits.load(Ordering::SeqCst), 1, "the last run's");
    probe.set(2);
    settled(&probe).await;
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

/// What each run of a reader saw.
type Seen<T> = Arc<Mutex<Vec<T>>>;

/// A load's first poll belongs to the poll that hands it over: a value that is there at once reaches the node's children
/// with the items beside it, in one run, whichever poll of the body it is (spec §3.6, §7.3 item 2).
#[lithia::test]
async fn a_value_there_at_once_lands_with_the_items_beside_it() {
    let n: SourceHandle<u32> = node!(1);
    let at_once = node!(|n| (a: u32, b: u32) { emit { a: ready(*n.get()), b: *n.get() } });
    let later = node!(async |n| (a: u32, b: u32) {
        let n: u32 = *n.get();
        emit { b: 10 * n };
        tokio::task::yield_now().await;
        emit { a: ready(n), b: n };
        tokio::task::yield_now().await;
    });
    let first: Seen<(u32, u32)> = Arc::default();
    let second: Seen<(u32, u32)> = Arc::default();
    let _first: DerivedHandle<()> =
        node!(|at_once.a as a, at_once.b as b| first.lock().unwrap().push((*a.get(), *b.get())));
    let _second: DerivedHandle<()> =
        node!(|later.a as a, later.b as b| second.lock().unwrap().push((*a.get(), *b.get())));
    settled(&n).await;
    n.set(2);
    settled(&n).await;
    assert_eq!(*first.lock().unwrap(), [(1, 1), (2, 2)]);
    assert_eq!(*second.lock().unwrap(), [(0, 10), (1, 1), (1, 20), (2, 2)]);
}

/// `node!(value)` is `node!({ emit { node: value } })`, and a value that is there at once is no state of its node on the
/// way: neither shows `Pending` (spec §7.6).
#[lithia::test]
async fn a_value_there_at_once_shows_no_pending() {
    let n: SourceHandle<u32> = node!(1);
    let shown_then: Seen<State> = Arc::default();
    let made: Arc<OnceLock<DerivedHandle<u32>>> = Arc::default();
    let node: DerivedHandle<u32> = node!(|n| {
        let (n, made, seen): (u32, Arc<OnceLock<DerivedHandle<u32>>>, Seen<State>) =
            (*n.get(), made.clone(), shown_then.clone());
        // It looks at its node in its first poll, as the body has ended.
        emit {
            node: async move {
                seen.lock().unwrap().extend(made.get().map(|node: &DerivedHandle<u32>| shown(node)));
                n
            },
        }
    });
    settled(&node).await;
    assert!(made.set(node.clone()).is_ok());
    let states: Seen<State> = Arc::default();
    let _state: DerivedHandle<()> = node!(|node.node.state() as state| states.lock().unwrap().push(*state.get()));
    for value in 2..=4 {
        n.set(value);
        settled(&node).await;
    }
    assert_eq!((*node.get(), &states.lock().unwrap()[..]), (4, &[State::Ready][..]));
    assert_eq!(*shown_then.lock().unwrap(), [State::Ready; 3]);
}

/// `flush` waits for the first poll of what a node awaits, never for its value (spec §3.6).
#[lithia::test]
async fn a_flush_waits_for_the_first_poll_of_a_load_and_not_for_its_value() {
    let short: SourceHandle<u32> = node!(ready(4));
    let block: SourceHandle<u32> = node!({ emit { node: ready(4) } });
    let polled: Arc<AtomicU32> = Arc::default();
    let polls: Arc<AtomicU32> = polled.clone();
    let never: SourceHandle<u32> = node!({
        emit {
            node: async move {
                polls.fetch_add(1, Ordering::SeqCst);
                pending().await
            },
        }
    });
    let seen: Seen<(u32, State)> = Arc::default();
    let _reader: DerivedHandle<()> =
        node!(|block, never.node.state() as state| seen.lock().unwrap().push((*block.get(), *state.get())));
    lithia::flush().await;
    assert_eq!((*short.get(), *block.get()), (4, 4));
    assert_eq!((polled.load(Ordering::SeqCst), state(&never)), (1, State::Pending));
    assert_eq!(*seen.lock().unwrap(), [(4, State::Pending)]);
}

/// A load that waits for the one let land holds up no window: `flush` returns with both under way (spec §7.3 item 4).
#[lithia::test]
async fn a_load_that_waits_for_another_holds_up_no_flush() {
    let n: SourceHandle<usize> = node!(0);
    let gates: Arc<Vec<Notify>> = Arc::new((0..3).map(|_: u32| Notify::new()).collect());
    let opens: Arc<Vec<Notify>> = gates.clone();
    let last: DerivedHandle<usize> = node!(|n| {
        let (n, gates): (usize, Arc<Vec<Notify>>) = (*n.get(), Arc::clone(gates));
        emit {
            node: async move {
                gates[n].notified().await;
                n
            },
        };
    });
    lithia::flush().await;
    for value in 1..=2 {
        n.set(value);
        lithia::flush().await;
    }
    assert_eq!((*last.get(), *last.node.state().get()), (0, State::Pending));
    opens[2].notify_one();
    opens[1].notify_one();
    until(|| (*last.get(), *last.node.state().get()) == (2, State::Ready)).await;
}

/// `load` of a value that is there at once is `set`: it has landed as the call returns, in the caller's batch (spec §3.3).
#[lithia::test]
async fn a_load_of_a_value_there_at_once_is_a_set() {
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let seen: Seen<(u32, u32, State)> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|a, b, a.node.state() as state| {
        seen.lock().unwrap().push((*a.get(), *b.get(), *state.get()));
    });
    lithia::flush().await;
    a.load(ready(2));
    assert_eq!((*a.get(), state(&a)), (2, State::Ready));
    b.set(2);
    lithia::flush().await;
    let probe: SourceHandle<u32> = b.clone();
    a.load(async move {
        probe.set(3);
        3
    });
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), [(1, 1, State::Ready), (2, 2, State::Ready), (3, 3, State::Ready)]);
}

/// A rerun that drops a load, polled or not, lets go of what waits for its first poll.
#[lithia::test]
async fn a_load_dropped_before_its_first_poll_holds_up_nothing() {
    let n: SourceHandle<u32> = node!(1);
    let host = node!(|n| (a: u32) { emit { a: ready(*n.get()) } });
    let seen: Seen<u32> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|host.a as a| seen.lock().unwrap().push(*a.get()));
    lithia::flush().await;
    for value in 2..=20 {
        n.set(value);
        for _ in 0..value % 5 {
            tokio::task::yield_now().await;
        }
        n.set(100 * value);
    }
    settled(&n).await;
    assert_eq!((*host.a.get(), seen.lock().unwrap().last().copied()), (2000, Some(2000)));
}

/// A write that drops the load a block awaits stops the block, and releases what the load's code created with it (spec
/// §8, §10.1).
#[lithia::test]
async fn a_write_that_drops_a_blocks_load_releases_what_its_code_created() {
    let base: usize = lithia::testing::live_nodes().await;
    let block: SourceHandle<u32> = node!({
        emit {
            node: async {
                node!(1u32); // held by the block's run
                pending::<u32>().await
            },
        };
    });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    block.set(5);
    assert_eq!((*block.get(), lithia::testing::live_nodes().await), (5, base + 1));
    block.load(ready(6));
    assert_eq!((*block.get(), lithia::testing::live_nodes().await), (6, base + 1));
}

/// A block dropped while its value is first awaited had not got its first run under way, whichever way it says so.
#[lithia::test]
async fn a_block_dropped_while_its_value_is_first_awaited_warns() {
    let _ = lithia_test::events(); // collect from the start
    let line: u32 = line!() + 1;
    let block: SourceHandle<u32> = node!({ emit { node: pending::<u32>() } });
    lithia::flush().await;
    drop(block);
    assert!(lithia_test::warned(file!(), "freed before its first run", line, Duration::from_secs(2)).await);
}

/// How many tasks the test's runtime has, itself aside: runs and loads, and whatever the test spawned.
fn tasks_alive() -> usize {
    tokio::runtime::Handle::current().metrics().num_alive_tasks()
}

/// Makes `write` in the scope of another task.
async fn elsewhere(write: impl FnOnce() + Send + 'static) {
    tokio::spawn(async move { write() }).await.unwrap();
}

/// A load dropped in its first poll leaves the windows that waited for it to the load that takes its place, whatever it
/// had emitted by then: `flush` shows a value as new as its scope's write (spec §3.6, §7.2).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 3))]
async fn a_load_dropped_in_its_first_poll_leaves_its_windows_to_what_takes_its_place() {
    for emitted in ["nothing", "a value", "a load"] {
        let n: SourceHandle<u32> = node!(1);
        let (second, third): (Arc<HeldInItsPoll>, Arc<HeldInItsPoll>) = Default::default();
        let (in_second, in_third): (Arc<HeldInItsPoll>, Arc<HeldInItsPoll>) = (second.clone(), third.clone());
        let host = node!(|n| (a: u32) {
            let (n, second, third): (u32, Arc<HeldInItsPoll>, Arc<HeldInItsPoll>) =
                (*n.get(), Arc::clone(in_second), Arc::clone(in_third));
            if n == 2 && *emitted != "nothing" {
                let a_load: bool = *emitted == "a load";
                emit { a: async move {
                    if a_load {
                        emit { a: ready(2) };
                    } else {
                        emit { a: 2 };
                    }
                    second.hold();
                    pending::<u32>().await
                } };
            } else {
                emit { a: async move {
                    match n {
                        2 => second.hold(),
                        3 => third.hold(),
                        _ => {}
                    }
                    n
                } };
            }
        });
        lithia::flush().await;
        n.set(2);
        let mut flush: Pin<Box<dyn Future<Output = ()>>> = Box::pin(async { lithia::flush().await });
        assert!(poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await);
        second.entered().await;
        elsewhere(move || n.set(3)).await;
        third.entered().await;
        second.let_go();
        until(|| tasks_alive() == 1).await;
        let waits: bool = poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await;
        third.let_go();
        assert!(waits, "the third load's first poll is due, the second emitted {emitted}");
        flush.await;
        assert_eq!((*host.a.get(), shown(&host.a)), (3, State::Ready), "the second emitted {emitted}");
    }
}

/// A load that waits for the one let land has its windows wait for that one's first poll: `flush` waits for the value
/// it ends with and the load that starts then, and for no async result (spec §3.7, §7.3 item 4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 3))]
async fn a_load_that_waits_holds_its_windows_through_the_first_poll_of_the_one_let_land() {
    for suspends in [false, true] {
        let n: SourceHandle<u32> = node!(1);
        let third: Arc<HeldInItsPoll> = Arc::default();
        let in_third: Arc<HeldInItsPoll> = third.clone();
        let host = node!(|n| (a: u32) {
            let (n, third, suspends): (u32, Arc<HeldInItsPoll>, bool) = (*n.get(), Arc::clone(in_third), *suspends);
            emit { a: async move {
                if n == 3 {
                    third.hold();
                }
                if n == 2 || (n == 3 && suspends) {
                    pending::<()>().await;
                }
                n
            } };
        });
        lithia::flush().await;
        n.set(2);
        lithia::flush().await;
        let writes: SourceHandle<u32> = n.clone();
        elsewhere(move || writes.set(3)).await;
        third.entered().await;
        n.set(4);
        let mut flush: Pin<Box<dyn Future<Output = ()>>> = Box::pin(async { lithia::flush().await });
        assert!(poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await);
        until(|| tasks_alive() == 1).await;
        let waits: bool = poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await;
        third.let_go();
        assert!(waits, "the third load's first poll is due, suspends: {suspends}");
        flush.await;
        let expected: (u32, State) = if suspends { (1, State::Pending) } else { (4, State::Ready) };
        assert_eq!((*host.a.get(), shown(&host.a)), expected, "suspends: {suspends}");
    }
}

/// A value that takes the place of a load within its first poll reaches the readers in the windows that waited for that
/// poll: they wait for the readers' runs on it, and for the poll no more (spec §3.6, §7.2).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 3))]
async fn a_value_that_takes_the_place_of_a_load_reaches_the_windows_that_waited_for_it() {
    let n: SourceHandle<u32> = node!(1);
    let (second, reads): (Arc<HeldInItsPoll>, Arc<HeldInItsPoll>) = Default::default();
    let (in_second, in_reader): (Arc<HeldInItsPoll>, Arc<HeldInItsPoll>) = (second.clone(), reads.clone());
    let host = node!(|n| (a: u32) {
        let (n, second): (u32, Arc<HeldInItsPoll>) = (*n.get(), Arc::clone(in_second));
        if n == 2 {
            emit { a: async move { second.hold(); 2u32 } };
        } else {
            emit { a: n };
        }
    });
    let a: DerivedHandle<u32> = host.a.clone();
    let reader: DerivedHandle<u32> = node!(|a| {
        if *a.get() == 3 {
            in_reader.hold();
        }
        *a.get()
    });
    lithia::flush().await;
    n.set(2);
    let mut flush: Pin<Box<dyn Future<Output = ()>>> = Box::pin(async { lithia::flush().await });
    assert!(poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await);
    second.entered().await;
    elsewhere(move || n.set(3)).await;
    reads.entered().await;
    // The second load and the reader's run: the host-node's has ended.
    until(|| tasks_alive() == 2).await;
    let waits: bool = poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await;
    reads.let_go();
    let settles: bool = !waits || tokio::time::timeout(Duration::from_secs(5), flush).await.is_ok();
    second.let_go();
    assert!(waits, "the reader's run on the third value is due");
    assert!(settles, "nothing waits for the second load any more");
    assert_eq!((*host.a.get(), *reader.get()), (3, 3));
}

/// A write in a load's code goes out in the windows and with the writers of the run that handed the load over, though the
/// code takes the place of another scope's load, whose windows wait for that value alone (spec §7.3 item 3, §7.4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_write_beside_an_emit_that_drops_a_load_goes_out_in_the_windows_of_its_own_code() {
    let (n, x, starts): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<bool>) = (node!(1), node!(0), node!(false));
    let (second, reads): (Arc<HeldInItsPoll>, Arc<HeldInItsPoll>) = Default::default();
    let reader: DerivedHandle<u32> = node!(|x| {
        if *x.get() == 7 {
            reads.hold();
        }
        *x.get()
    });
    let (awaited, goes_on): (Arc<Notify>, Arc<Notify>) = Default::default();
    let host = node!(async |n| (a: u32, b: u32) {
        let n: u32 = *n.get();
        if n == 2 {
            let second: Arc<HeldInItsPoll> = second.clone();
            emit { b: async move { second.hold(); 2u32 } };
        }
        if n == 3 {
            let (awaited, goes_on, x): (Arc<Notify>, Arc<Notify>, SourceHandle<u32>) =
                (awaited.clone(), goes_on.clone(), x.clone());
            emit { a: async move {
                tokio::task::yield_now().await;
                awaited.notify_one();
                goes_on.notified().await;
                x.set(7);
                emit { b: 5 };
                pending::<u32>().await
            } };
            pending::<()>().await;
        }
    });
    let to_n: Setter<u32> = n.setter();
    let writer: String = format!("writer={}:{}:", file!(), line!() + 1);
    let _starter: DerivedHandle<u32> = node!(|starts, x| {
        if *starts.get() {
            to_n.set(3);
        }
        *x.get()
    });
    lithia::flush().await;
    let by_another: SourceHandle<u32> = n.clone();
    elsewhere(move || by_another.set(2)).await;
    second.entered().await;
    starts.set(true);
    {
        let mut flush = std::pin::pin!(lithia::flush());
        let _: Poll<()> = poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx))).await;
    }
    awaited.notified().await;
    let cut_before: usize = cuts(&writer);
    goes_on.notify_one();
    reads.entered().await;
    let mut flush: Pin<Box<dyn Future<Output = ()>>> = Box::pin(async { lithia::flush().await });
    let waits: bool = poll_fn(|cx: &mut Context<'_>| Poll::Ready(flush.as_mut().poll(cx).is_pending())).await;
    reads.let_go();
    second.let_go();
    assert!(waits, "the reader's run on the load's write is due");
    lithia::flush().await;
    assert_eq!((*reader.get(), *host.b.get()), (7, 5));
    assert!(cuts(&writer) > cut_before, "the node whose write brought the load about ran again on its own chain");
}

/// What the code of a load does once a write has dropped it, in the poll that is under way, lands nowhere: not in the
/// output it is for, and not in another (spec §3.6).
#[lithia::test]
async fn a_dropped_loads_code_writes_to_no_output() {
    for (is_dropped, hands_over) in [(true, false), (true, true), (false, false), (false, true)] {
        let (to_a, opened): (Arc<OnceLock<Setter<u32>>>, Arc<Notify>) = Default::default();
        let ended: CountsDrop = CountsDrop(Arc::default());
        let drops: Arc<AtomicU32> = ended.0.clone();
        let host = node!((a: u32, b: u32) {
            let (to_a, gate): (Arc<OnceLock<Setter<u32>>>, Arc<Notify>) = (to_a.clone(), opened.clone());
            emit { b: 5 };
            emit { a: async move {
                let _held: CountsDrop = ended;
                gate.notified().await;
                if is_dropped {
                    to_a.get().expect("the host-node is made").set(99);
                }
                if hands_over {
                    emit { b: async { 7 } };
                } else {
                    emit { b: 7 };
                }
                1
            } };
        });
        assert!(to_a.set(host.a.setter()).is_ok());
        lithia::flush().await;
        opened.notify_one();
        until(|| drops.load(Ordering::SeqCst) == 1).await;
        settled(&host).await;
        let expected: (u32, u32) = if is_dropped { (99, 5) } else { (1, 7) };
        assert_eq!((*host.a.get(), *host.b.get()), expected, "dropped {is_dropped}, hands over {hands_over}");
    }
}
