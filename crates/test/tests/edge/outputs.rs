// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: emits as items, supersession, state, lifetimes and options per output (spec §3.7, §7.6).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{Accessor, Changes, DerivedHandle, Setter, SourceHandle, State, Unsettable, node};
use tokio::sync::Notify;

use crate::waits_for_first_polls::{Gate, Hold, gate};

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

#[lithia::test]
async fn a_synchronous_run_publishes_its_emits_as_one_item() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (a) {
        emit { a: *n.get() };
        emit { a: *n.get() * 10 };
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|b.a| seen.lock().unwrap().push(*b.a.get()));
    lithia::flush().await;
    n.set(2);
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), vec![10, 20], "the last emit of a run, once per run");
}

#[lithia::test]
async fn a_reader_of_the_node_and_an_output_sees_each_run_whole() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (twice) {
        emit { twice: *n.get() * 2 };
        *n.get()
    });
    let pairs: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|b, b.twice| pairs.lock().unwrap().push((*b.node.get(), *b.twice.get())));
    for v in 2..6 {
        n.set(v);
        lithia::flush().await;
    }
    for (value, twice) in pairs.lock().unwrap().iter() {
        assert_eq!(*twice, value * 2, "never one part of a run without the other");
    }
}

#[lithia::test]
async fn a_superseded_runs_emits_are_discarded() {
    let n: SourceHandle<u32> = node!(0);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let b = node!(async |n| (out: u32) {
        let v: u32 = *n.get();
        if v == 1 {
            gate.notified().await;
        }
        emit { out: v };
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|b.out| seen.lock().unwrap().push(*b.out.get()));
    lithia::testing::settled(&b.out).await;
    n.set(1); // this run waits on the gate
    lithia::flush().await;
    n.set(2); // and is superseded
    lithia::testing::settled(&b.out).await;
    gate.notify_waiters();
    lithia::flush().await;
    assert_eq!(*b.out.get(), 2);
    assert!(!seen.lock().unwrap().contains(&1), "the superseded run's emit never publishes");
}

#[lithia::test]
async fn an_async_body_publishes_each_emit_as_a_yield_would() {
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let fed = node!((last: u32) async move {
        while let Some(v) = rx.recv().await {
            emit { last: v };
        }
    });
    let mut stream: Changes<u32> = fed.last.changes();
    for v in [3u32, 4, 5] {
        tx.send(v).unwrap();
        while let Some(item) = stream.next().await {
            if *item == v {
                break;
            }
        }
    }
    assert_eq!(*fed.last.get(), 5);
}

/// `equals` decides from the first value on, for which an output holds its `init` or its type's default, as a derived node
/// does (spec §3.7 rule 5, §6.4).
#[lithia::test]
async fn an_outputs_equals_decides_whether_it_changed() {
    let n: SourceHandle<u32> = node!(1);
    let own: DerivedHandle<u32> = node!(|n| *n.get(), { equals: |a: &u32, b: &u32| a / 10 == b / 10 });
    let b = node!(|n| (tens { equals: |a: &u32, b: &u32| a / 10 == b / 10 }) {
        emit { tens: *n.get() };
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let _reader: DerivedHandle<u32> = node!(|b.tens| {
        runs.fetch_add(1, Ordering::SeqCst);
        *b.tens.get()
    });
    lithia::flush().await;
    assert_eq!((count(&runs), *b.tens.get(), *own.get()), (1, 0, 0), "equal by tens to the default");
    n.set(12);
    lithia::flush().await;
    assert_eq!((count(&runs), *b.tens.get(), *own.get()), (2, 12, 12));
    n.set(17);
    lithia::flush().await;
    assert_eq!((count(&runs), *b.tens.get(), *own.get()), (2, 12, 12));
}

#[lithia::test]
async fn outputs_chain_through_nodes_with_outputs() {
    let n: SourceHandle<u32> = node!(3);
    let first = node!(|n| (low, high) { emit { low: *n.get() % 10, high: *n.get() / 10 } });
    let second = node!(|first.low| (doubled) { emit { doubled: *first.low.get() * 2 } });
    let third: DerivedHandle<u32> = node!(|second.doubled| *second.doubled.get() + 1);
    lithia::flush().await;
    assert_eq!(*third.get(), 7);
    n.set(14);
    lithia::flush().await;
    assert_eq!((*first.high.get(), *third.get()), (1, 9));
}

#[lithia::test]
async fn an_output_keeps_its_node_alive() {
    let n: SourceHandle<u32> = node!(1);
    let low: DerivedHandle<u32> = {
        let b = node!(|n| (low) { emit { low: *n.get() % 10 } });
        b.low.clone()
    };
    let reader: DerivedHandle<u32> = {
        let c = node!(|n| (tens) { emit { tens: *n.get() / 10 } });
        node!(|c.tens| *c.tens.get())
    };
    n.set(25);
    lithia::flush().await;
    assert_eq!((*low.get(), *reader.get()), (5, 2));
}

#[lithia::test]
async fn an_output_fails_with_its_host_node_only_if_its_resilience_says_so() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (a, c { resilience: NONE }) {
        assert!(*n.get() != 0, "zero");
        emit { a: *n.get(), c: *n.get() };
    });
    lithia::flush().await;
    assert!(b.a.node.state().get() == State::Ready);
    n.set(0);
    lithia::flush().await;
    assert!(b.node.state().get() == State::Failed);
    assert!(b.a.node.state().get() == State::Ready);
    assert!(b.c.node.state().get() == State::Failed);
    n.set(2); // a later run recovers it
    lithia::flush().await;
    assert!(b.c.node.state().get() == State::Ready);
    lithia::dispose(&b);
    assert!(b.a.node.state().get() == State::Ready);
    assert!(b.c.node.state().get() == State::Failed);
    assert_eq!(
        (*b.c.node.error().get()).as_ref().map(|error: &Arc<lithia::Failure>| error.message.clone()),
        Some("host disposed".to_string())
    );
}

#[lithia::test]
async fn a_write_after_creation_replaces_the_creation_emit() {
    // The creation run is part of no batch: its emits are the outputs' first values (spec §3.7 rule 4).
    let s = node!((x: u32) { emit { x: 1 } });
    s.x.set(5);
    lithia::flush().await;
    assert_eq!(*s.x.get(), 5);
}

#[lithia::test]
async fn a_source_output_offers_the_views_a_source_node_does() {
    let s = node!((x: u32, label: String) {
        emit { x: 1, label: "one".to_string() };
    });
    s.x.setter().set(2);
    s.label.modify(|l: &mut String| l.push('!'));
    assert_eq!((*s.x.accessor().get(), s.label.get().as_str()), (2, "one!"));
}

#[lithia::test]
async fn a_write_to_an_output_failed_with_its_host_node_shows_once_that_recovers() {
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let fed = node!((level: u32 { resilience: NONE }) async move {
        while let Some(v) = rx.recv().await {
            assert!(v != 0, "zero");
            emit { level: v };
        }
    });
    tx.send(0).unwrap(); // the block panics: the host-node and its output fail
    while fed.level.node.state().get() != State::Failed {
        tokio::task::yield_now().await;
    }
    fed.level.set(9);
    lithia::flush().await;
    let both = || -> (State, State) { (*fed.node.state().get(), *fed.level.node.state().get()) };
    assert_eq!((*fed.level.get(), both()), (9, (State::Failed, State::Failed)));
    fed.node.set(());
    lithia::flush().await;
    assert_eq!((*fed.level.get(), both()), (9, (State::Ready, State::Ready)));
}

#[lithia::test]
async fn every_output_has_a_change_stamp_of_its_own_however_many_there_are() {
    let wide = node!((o0: u32, o1: u32, o2: u32, o3: u32, o4: u32, o5: u32, o6: u32, o7: u32, o8: u32, o9: u32, o10: u32, o11: u32, o12: u32, o13: u32, o14: u32, o15: u32, o16: u32, o17: u32, o18: u32, o19: u32, o20: u32, o21: u32, o22: u32, o23: u32, o24: u32, o25: u32, o26: u32, o27: u32, o28: u32, o29: u32, o30: u32, o31: u32, o32: u32, o33: u32, o34: u32, o35: u32, o36: u32, o37: u32, o38: u32, o39: u32, o40: u32, o41: u32, o42: u32, o43: u32, o44: u32, o45: u32, o46: u32, o47: u32, o48: u32, o49: u32, o50: u32, o51: u32, o52: u32, o53: u32, o54: u32, o55: u32, o56: u32, o57: u32, o58: u32, o59: u32, o60: u32, o61: u32, o62: u32, o63: u32) {});
    let (low, high): (Arc<AtomicU32>, Arc<AtomicU32>) = (Arc::default(), Arc::default());
    let _low: DerivedHandle<u32> = node!(|wide.o5| {
        low.fetch_add(1, Ordering::SeqCst);
        *wide.o5.get()
    });
    let _high: DerivedHandle<u32> = node!(|wide.o63| {
        high.fetch_add(1, Ordering::SeqCst);
        *wide.o63.get()
    });
    lithia::flush().await;
    wide.o10.set(1); // a change stamp of its own: neither reader runs
    lithia::flush().await;
    assert_eq!((count(&low), count(&high)), (1, 1));
    wide.o62.set(1); // past the sixtieth, still a change stamp of its own: neither reader runs
    lithia::flush().await;
    assert_eq!((count(&low), count(&high)), (1, 1));
    wide.o63.set(2); // the last output's reader runs for its own change alone
    lithia::flush().await;
    assert_eq!((count(&low), count(&high)), (1, 2));
}

#[lithia::test]
async fn a_reader_of_one_output_of_a_derived_host_node_runs_for_its_changes_alone() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (tens: u32, ones: u32) { emit { tens: *n.get() / 10, ones: *n.get() % 10 } });
    let (tens, ones): (Arc<AtomicU32>, Arc<AtomicU32>) = (Arc::default(), Arc::default());
    let _tens: DerivedHandle<u32> = node!(|split.tens| {
        tens.fetch_add(1, Ordering::SeqCst);
        *split.tens.get()
    });
    let _ones: DerivedHandle<u32> = node!(|split.ones| {
        ones.fetch_add(1, Ordering::SeqCst);
        *split.ones.get()
    });
    lithia::flush().await;
    assert_eq!((count(&tens), count(&ones)), (1, 1));
    n.set(2); // the run reaches every edge to its node; each takes its own output's change
    lithia::flush().await;
    assert_eq!((count(&tens), count(&ones)), (1, 2));
    n.set(12);
    lithia::flush().await;
    assert_eq!((count(&tens), count(&ones)), (2, 2));
}

#[lithia::test]
async fn an_emit_ends_the_protection_of_a_run_that_took_over() {
    let n: SourceHandle<u32> = node!(0);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let b = node!(async |n| (out { init: 100u32 }) {
        let v: u32 = *n.get();
        loop {
            emit { out: v };
            gate.notified().await;
        }
    });
    let mut stream: Changes<u32> = b.out.changes();
    for want in [0u32, 1, 2] {
        n.set(want); // each write supersedes the run before, unprotected since its poll that emitted ended
        while let Some(value) = stream.next().await {
            if *value == want {
                break;
            }
        }
    }
    assert_eq!(*b.out.get(), 2);
    lithia::dispose(&b);
}

/// A run that took over propagation windows is unprotected by an emit its output's value equals as well, so a body that
/// never ends is superseded by the next input once it has emitted (spec §7.3 item 4, Case BS).
#[lithia::test]
async fn an_emit_of_its_outputs_own_value_ends_the_protection_of_a_run_that_took_over() {
    let n: SourceHandle<u32> = node!(0);
    let polled: Arc<AtomicU32> = Arc::default();
    let b = node!(async |n| (status { init: 7u32 }) {
        let v: u32 = *n.get();
        emit { status: if v == 2 { 2 } else { 7 } };
        polled.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
    });
    lithia_test::until(|| count(&polled) == 1).await;
    n.set(1); // supersedes the first run; the run that takes over emits only the value its output has
    lithia_test::until(|| count(&polled) == 2).await;
    n.set(2); // supersedes that run in turn, whose poll that emitted ended its protection
    lithia_test::until(|| *b.status.get() == 2).await;
    lithia::dispose(&b);
}

#[lithia::test]
async fn a_reader_of_a_host_node_and_its_output_reruns_on_either() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (c) {
        emit { c: 0u32 };
        *n.get()
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let _reader: DerivedHandle<u32> = node!(|b, b.c| {
        runs.fetch_add(1, Ordering::SeqCst);
        *b.node.get() + *b.c.get()
    });
    lithia::flush().await;
    n.set(2); // only the host-node's own value changes
    lithia::flush().await;
    assert_eq!(count(&runs), 2);
}

/// `None` for zero, so a body can leave early with `?`.
fn nonzero(v: u32) -> Option<u32> {
    (v != 0).then_some(v)
}

#[lithia::test]
async fn an_output_whose_emit_a_macro_left_before_stays_pending() {
    let n: SourceHandle<u32> = node!(0);
    let b = node!(|n| (len) {
        let text: String = format!("{}", nonzero(*n.get())?);
        emit { len: text.len() as u32 };
        Some(())
    });
    lithia::flush().await;
    assert_eq!(
        (*b.len.get(), *b.len.node.state().get()),
        (0, State::Pending),
        "the body left before the emit, and gave it no value"
    );
    n.set(42);
    lithia::flush().await;
    assert!(b.len.node.state().get() == State::Ready);
    assert_eq!(*b.len.get(), 2);
}

macro_rules! leave_where {
    ($leaves:expr) => {
        if $leaves {
            return;
        }
    };
}

/// A macro before an emit may leave the body, as this one does: the output shows its `init` and is `Pending` until a run
/// gives it a value (spec §3.7 rule 5).
#[lithia::test]
async fn an_output_whose_emit_a_macro_may_leave_before_shows_its_init_as_pending() {
    let (n, source_leaves): (SourceHandle<u32>, bool) = (node!(0), true);
    let b = node!(|n| (len { init: 9u32 }) {
        leave_where!(*n.get() == 0);
        emit { len: *n.get() };
    });
    assert_eq!((*b.len.get(), *b.len.node.state().get()), (9, State::Pending));
    lithia::flush().await;
    assert_eq!(
        (*b.len.get(), *b.len.node.state().get()),
        (9, State::Pending),
        "the body left before the emit, and gave it no value"
    );
    n.set(4);
    lithia::flush().await;
    assert_eq!((*b.len.get(), *b.len.node.state().get()), (4, State::Ready));
    let source = node!((len: u32 { init: 9 }) {
        leave_where!(source_leaves);
        emit { len: 4 };
    });
    assert_eq!((*source.len.get(), *source.len.node.state().get()), (9, State::Pending), "nor does a source's block");
}

/// A reader and a stream of an output's state see it leave `Pending` at its first emit, though its host-node is `Ready`
/// all along; and a reader of the host-node's state sees nothing (spec §3.7 rule 5, §7.6).
#[lithia::test]
async fn an_outputs_state_changes_at_its_first_emit_though_its_host_node_stays_ready() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let opened: Arc<Notify> = gate.clone();
    let b = node!((len: u32) async move {
        emit { node: 1u32 };
        opened.notified().await;
        emit { len: 2 };
    });
    // Not on the value, which shows from the emit on: the state shows once the poll has ended.
    lithia_test::until(|| *b.node.state().get() == State::Ready).await;
    assert_eq!(*b.node.get(), 1);
    let runs: Arc<AtomicU32> = Arc::default();
    let ready: DerivedHandle<bool> = node!(|b.len.node.state() as state| *state.get() == State::Ready);
    let _of_the_host: DerivedHandle<()> = node!(|b.node.state() as state| {
        runs.fetch_add(1, Ordering::SeqCst);
        assert_eq!(*state.get(), State::Ready);
    });
    let mut states: lithia::StateReader = b.len.node.state();
    lithia::flush().await;
    assert_eq!((*b.node.state().get(), *b.len.node.state().get()), (State::Ready, State::Pending));
    assert_eq!((states.next().await.as_deref(), *ready.get()), (Some(&State::Pending), false));
    gate.notify_one();
    let seen: Option<lithia::Ref<State>> = tokio::time::timeout(std::time::Duration::from_secs(10), states.next())
        .await
        .expect("the emit woke the stream");
    assert_eq!(seen.as_deref(), Some(&State::Ready));
    lithia_test::until(|| *ready.get()).await;
    lithia::testing::settled(&b).await;
    assert_eq!(count(&runs), 1, "a reader of the host-node's state ran for a change of an output's");
}

/// A value shows from its emit on, and the state it changes once the emitting poll has ended: a reader of the state made
/// between the two sees `Pending`, and reruns (spec §3.4, §7.6).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn an_emitted_value_shows_before_the_state_it_changes() {
    let (held, first_poll): (Hold, Gate) = gate();
    let b: SourceHandle<u32> = node!(async move {
        emit { node: 1u32 };
        held.hold();
        std::future::pending::<()>().await;
    });
    lithia_test::until(|| *b.get() == 1).await;
    assert_eq!(*b.node.state().get(), State::Pending);
    let seen: Arc<Mutex<Vec<State>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|b.node.state() as state| seen.lock().unwrap().push(*state.get()));
    lithia_test::until(|| *seen.lock().unwrap() == [State::Pending]).await;
    first_poll.open();
    lithia::flush().await;
    assert_eq!(
        (*b.node.state().get(), seen.lock().unwrap().as_slice()),
        (State::Ready, [State::Pending, State::Ready].as_slice())
    );
}

/// A write from outside ends the `Pending` of an output its feed has yet to emit, and its state's readers rerun.
#[lithia::test]
async fn a_reader_of_a_source_outputs_state_reruns_at_its_first_write() {
    let s = node!((x: u32, y: u32) async { std::future::pending::<()>().await; emit { x: 1, y: 1 } });
    let states: DerivedHandle<(State, State)> = node!(|s.x.node.state() as x, s.y.node.state() as y| (*x.get(), *y.get()), { init: (State::Ghost, State::Ghost) });
    lithia::flush().await;
    assert_eq!(*states.get(), (State::Pending, State::Pending), "not emitted yet");
    s.x.set(5);
    lithia::flush().await;
    assert_eq!(*states.get(), (State::Ready, State::Pending), "the write ended the output's own wait");
}

/// A feed of its outputs alone is stopped by a write to its own value too, `()` as it is (spec §3.7 rule 4).
#[lithia::test]
async fn a_write_to_a_feeds_own_value_stops_it_though_it_emits_its_outputs_alone() {
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let fed = node!((last: u32) async move {
        while let Some(v) = rx.recv().await {
            emit { last: v };
        }
    });
    tx.send(7).expect("the body receives");
    lithia_test::until(|| *fed.last.get() == 7).await;
    fed.node.set(()); // the host-node's own value, written from outside
    lithia::testing::settled(&fed).await;
    assert!(tx.is_closed(), "the body stopped, and its receiver went with it");
    assert_eq!(*fed.last.get(), 7);
    assert!(fed.node.state().get() == State::Ready);
}

#[lithia::test]
async fn emit_works_inside_select() {
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let fed = node!((last: u32) async move {
        loop {
            tokio::select! {
                Some(v) = rx.recv() => { emit { last: v } }
                else => break,
            }
        }
    });
    let mut stream: Changes<u32> = fed.last.changes();
    tx.send(5).expect("the body receives");
    while let Some(value) = stream.next().await {
        if *value == 5 {
            break;
        }
    }
    assert_eq!(*fed.last.get(), 5);
}

/// Two emits of one output in one run: the later is kept, compared with what the earlier left, so an
/// emit equal to the output's value before the run still replaces a different one before it (spec §3.7 rules 2, 3).
#[lithia::test]
async fn the_later_of_two_emits_of_an_output_in_a_run_is_kept() {
    let n: SourceHandle<(u32, u32)> = node!((5, 5));
    let b = node!(|n| (out: u32) {
        let (first, then): (u32, u32) = *n.get();
        emit { out: first };
        emit { out: then };
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let reader: DerivedHandle<u32> = node!(|b.out| {
        runs.fetch_add(1, Ordering::SeqCst);
        *b.out.get()
    });
    lithia::flush().await;
    assert_eq!((count(&runs), *reader.get()), (1, 5));
    n.set((7, 5)); // different, then equal to the value before the run: the output passes 7 and ends at 5
    lithia::flush().await;
    assert_eq!((count(&runs), *reader.get()), (2, 5));
    n.set((5, 8)); // equal, then different: 8 lands
    lithia::flush().await;
    assert_eq!((count(&runs), *reader.get()), (3, 8));
    n.set((8, 8)); // equal twice: nothing changes
    lithia::flush().await;
    assert_eq!((count(&runs), *reader.get()), (3, 8));
}

/// An emit equal to an output's `init` is its first value, which ends its `Pending` (spec §3.4, §3.7 rule 5).
#[lithia::test]
async fn an_output_emitted_its_init_is_ready() {
    let n: SourceHandle<u32> = node!(0);
    let b = node!(|n| (out: u32) {
        let v: u32 = *n.get();
        if v < 10 {
            emit { out: v };
            emit { out: v };
        }
    });
    let _reader: DerivedHandle<u32> = node!(|b.out| *b.out.get());
    lithia::flush().await;
    assert!(b.out.node.state().get() == State::Ready, "emitted its init only");
    n.set(3);
    lithia::flush().await;
    assert!(b.out.node.state().get() == State::Ready);
    assert_eq!(*b.out.get(), 3);
}

/// A first write equal to the default an output holds makes it `Ready`, which readers of its state hear, and is no change
/// to readers of its value (spec §3.7 rule 5, §6.4).
#[lithia::test]
async fn a_first_write_equal_to_the_default_of_an_output_reaches_readers_of_its_state_alone() {
    let host = node!((first: u32) {});
    let runs: Arc<AtomicU32> = Arc::default();
    let counted: Arc<AtomicU32> = runs.clone();
    let reader: DerivedHandle<u32> = node!(|host.first| {
        counted.fetch_add(1, Ordering::SeqCst);
        *host.first.get()
    });
    let ready: DerivedHandle<bool> = node!(|host.first.node.state() as state| *state.get() == State::Ready);
    lithia::testing::settled(&reader).await;
    lithia::testing::settled(&ready).await;
    assert_eq!((*host.first.node.state().get(), *ready.get(), count(&runs)), (State::Pending, false, 1));
    host.first.set(0);
    lithia::flush().await;
    assert_eq!((*host.first.node.state().get(), *ready.get(), count(&runs)), (State::Ready, true, 1));
}

/// An emit commits when it is made, so a write made after it in the same poll replaces it (spec §3.7 rule 4, Case CB).
#[lithia::test]
async fn an_emit_commits_when_made_so_a_write_after_it_is_kept() {
    let (to_writer, at_writer): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) =
        std::sync::mpsc::channel();
    let (to_body, at_body): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let slot: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
    let go: Arc<Notify> = Arc::new(Notify::new());
    let writer: std::thread::JoinHandle<()> = {
        let slot: Arc<Mutex<Option<SourceHandle<u32>>>> = slot.clone();
        std::thread::spawn(move || {
            at_writer.recv().unwrap();
            let x: SourceHandle<u32> = slot.lock().unwrap().clone().expect("set before the body emits");
            assert_eq!(*x.get(), 1, "the emit is visible at once, before its poll ends");
            x.set(3);
            to_body.send(()).unwrap();
        })
    };
    let started: Arc<Notify> = go.clone();
    let fed = node!((x: u32) async move {
        started.notified().await;
        emit { x: 1 }; // a write: it commits here, so the write below comes after it
        to_writer.send(()).unwrap();
        at_body.recv().unwrap();
    });
    *slot.lock().unwrap() = Some(fed.x.clone());
    go.notify_one();
    while !writer.is_finished() {
        tokio::task::yield_now().await;
    }
    writer.join().unwrap();
    lithia::testing::settled(&fed.x).await;
    assert_eq!(*fed.x.get(), 3, "the write, committed after the emit, is kept");
}

#[lithia::test]
async fn a_synchronous_bodys_emits_are_visible_one_by_one() {
    let n: SourceHandle<u32> = node!(1);
    let slot: Arc<Mutex<Option<DerivedHandle<u32>>>> = Arc::default();
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let host = node!(|n| (first: u32, second: u32) {
        emit { first: *n.get() };
        // The first emit is a write, visible to every read before the body goes on.
        if let Some(first) = slot.lock().unwrap().as_ref() {
            seen.lock().unwrap().push((*n.get(), *first.get()));
        }
        emit { second: *n.get() * 2 };
    });
    *slot.lock().unwrap() = Some(host.first.clone());
    lithia::flush().await;
    n.set(4);
    lithia::testing::settled(&host.second).await;
    // Its first run comes after the slot is filled, at the batch boundary: both runs read their own emit.
    assert_eq!(*seen.lock().unwrap(), vec![(1, 1), (4, 4)]);
    assert_eq!((*host.first.get(), *host.second.get()), (4, 8));
}

#[lithia::test]
async fn an_emit_before_a_panic_lands_as_a_write_does() {
    let n: SourceHandle<u32> = node!(0);
    let g = node!(|n| (out: u32) {
        let v: u32 = *n.get();
        emit { out: v };
        assert!(v != 5, "five");
    });
    lithia::flush().await;
    n.set(5); // the emit commits, then the body panics: a failure of the node, which leaves the output its value
    lithia::flush().await;
    assert_eq!((*g.out.get(), *g.out.node.state().get()), (5, State::Ready));
    assert_eq!(g.node.state().get(), State::Failed);
}

#[lithia::test]
async fn an_emit_from_a_superseded_run_is_refused_when_made() {
    let n: SourceHandle<u32> = node!(0);
    let (to_writer, at_writer): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) =
        std::sync::mpsc::channel();
    let (to_body, at_body): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let to_writer: Arc<Mutex<std::sync::mpsc::Sender<()>>> = Arc::new(Mutex::new(to_writer));
    let at_body: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(at_body));
    let input: SourceHandle<u32> = n.clone();
    let writer: std::thread::JoinHandle<()> = std::thread::spawn(move || {
        at_writer.recv().unwrap();
        input.set(2); // supersedes the run in flight, mid-poll
        to_body.send(()).unwrap();
    });
    let b = node!(async |n| (out { init: 100u32 }) {
        let v: u32 = *n.get();
        if v == 1 {
            to_writer.lock().unwrap().send(()).unwrap();
            at_body.lock().unwrap().recv().unwrap();
            emit { out: 7 }; // made after its run was superseded: refused
        }
    });
    lithia::testing::settled(&b.out).await;
    n.set(1);
    while !writer.is_finished() {
        tokio::task::yield_now().await;
    }
    writer.join().unwrap();
    lithia::testing::settled(&b.out).await;
    assert_eq!(*b.out.get(), 100, "the superseded run's emit never landed");
}

/// A sub-graph's `accessor()` reads its own nodes and `setter()` writes them, nested sub-graphs alike;
/// a sub-node that cannot be set is an `Unsettable` in the setter (spec §3.7).
#[lithia::test]
async fn a_sub_graphs_accessor_and_setter_are_views_of_its_own_nodes() {
    let graph = node!(x: 1u32, y: 2u32, sum: |x, y| *x.get() + *y.get(), inner: node!(z: 5u32));
    let read = graph.accessor();
    let x: &Accessor<u32> = &read.x;
    let sum: &Accessor<u32> = &read.sum;
    let z: &Accessor<u32> = &read.inner.z;
    let set = graph.setter();
    let set_x: &Setter<u32> = &set.x;
    let set_z: &Setter<u32> = &set.inner.z;
    let unsettable: Unsettable<u32> = set.sum;
    set_x.set(10);
    set_z.set(6);
    lithia::flush().await;
    lithia::testing::settled(sum).await;
    assert_eq!((*x.get(), *sum.get(), *z.get()), (10, 12, 6));
    assert_eq!((*graph.x.get(), *graph.inner.z.get()), (10, 6), "the views reach the same nodes");
    assert_eq!(format!("{unsettable:?}"), "Unsettable");
    let read_again: Unsettable<u32> = read.setter().x; // an accessor has no setter
    let _ = read_again;
    let n: SourceHandle<u32> = node!(7);
    let split = node!(|n| (low, high) {
        emit { low: *n.get() % 10, high: *n.get() / 10 };
    });
    let low: Accessor<u32> = split.accessor().low.clone();
    let no_low: Unsettable<u32> = split.setter().low;
    let _ = no_low;
    lithia::testing::settled(&low).await;
    assert_eq!(*low.get(), 7);
    // The setter view of a source host-node sets its host by its `node`, and reflows it, as the host's own setter does.
    let made = node!((a: u32) {
        emit { a: 1 };
        5u32
    });
    let set_made = made.setter();
    set_made.node.set(6);
    assert_eq!(set_made.node.try_set(7), Ok(()));
    lithia::reflow(&set_made);
    lithia::flush().await;
    assert_eq!((*made.node.get(), *made.a.get()), (7, 1));
}

#[lithia::test]
async fn typed_outputs_and_fields_hold_their_types_and_run_as_untyped_ones() {
    let n: SourceHandle<u32> = node!(42);
    let split = node!(|n| (pub low: u64, high: u8) {
        emit { low: u64::from(*n.get() % 10), high: 4 };
    });
    let rect = node!(pub w: u64 = 2, h: u64 = 3, area: u64 = |w, h| *w.get() * *h.get(), pub view: u64 = w.accessor());
    let next = node!(|n| pub(crate) next: u64 { emit { next: u64::from(*n.get()) + 1 } });
    let low: &DerivedHandle<u64> = &split.low;
    let high: &DerivedHandle<u8> = &split.high;
    let w: &SourceHandle<u64> = &rect.w;
    let area: &DerivedHandle<u64> = &rect.area;
    let view: &Accessor<u64> = &rect.view;
    lithia::testing::settled(area).await;
    lithia::testing::settled(&split).await;
    lithia::testing::settled(&next.next).await;
    assert_eq!((*low.get(), *high.get(), *area.get(), *next.next.get()), (2, 4, 6, 43));
    w.set(5);
    n.set(7);
    lithia::flush().await;
    assert_eq!((*low.get(), *area.get(), *view.get(), *next.next.get()), (7, 15, 5, 8));
}

/// Notes that the block holding it was dropped.
struct NotesDrop(Arc<AtomicU32>);

impl Drop for NotesDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// An empty output list is no outputs: a write stops the block and clears its failure, as it does for the same node
/// written without the list (spec §3.7, §7.3 item 5).
#[lithia::test]
async fn a_write_stops_a_block_with_an_empty_output_list() {
    let dropped: Arc<AtomicU32> = Arc::default();
    let feed = node!(() async {
        let _noted: NotesDrop = NotesDrop(dropped.clone());
        std::future::pending::<u32>().await
    });
    lithia::flush().await;
    assert!(feed.node.state().get() == State::Pending);
    feed.node.set(5);
    lithia::testing::settled(&feed).await;
    // The write stopped the block, which its task lets go of.
    lithia_test::until(|| count(&dropped) == 1).await;
    assert!(feed.node.state().get() == State::Ready);
    assert_eq!(*feed.node.get(), 5);
    let failing = node!(() async {
        assert!(count(dropped) == 0, "the block fails");
        1u32
    });
    lithia::testing::settled(&failing).await;
    assert!(failing.node.state().get() == State::Failed);
    failing.node.set(6);
    lithia::flush().await;
    assert!(failing.node.state().get() == State::Ready && failing.node.error().get().is_none());
}

/// Every form of `node!` takes an empty output list, and makes the node it makes without one (spec §3.7).
#[lithia::test]
async fn every_form_with_an_empty_output_list_is_the_node_without_one() {
    let n = node!(() { 1u32 });
    let twice = node!(|n| () { *n.node.get() * 2 });
    let later = node!(async |n| () {
        tokio::task::yield_now().await;
        *n.node.get() * 3
    });
    let awaited = node!(|n| () { std::future::ready(*n.node.get() * 4) });
    lithia::flush().await;
    n.node.set(2);
    lithia::testing::settled(&n).await;
    assert_eq!((*n.node.get(), *twice.node.get(), *later.node.get(), *awaited.node.get()), (2, 4, 6, 8));
}

/// A dependency on a sub-node may lie any depth down, and any may go by another name in the body, its state and its
/// error too; each is an edge to that node alone (spec §3.7 rule 7).
#[lithia::test]
async fn a_dependency_lies_any_depth_down_and_goes_by_the_name_it_is_given() {
    let form = node!(pos: node!(x: 1u32, y: 2u32), count: 0u32);
    let count: SourceHandle<u32> = node!(10);
    let runs: Arc<AtomicU32> = Arc::default();
    let sum: DerivedHandle<u32> = node!(|form.pos.x, form.pos.y as y, count as base| {
        runs.fetch_add(1, Ordering::SeqCst);
        form.pos.x.get() + y.get() + base.get()
    });
    let state: DerivedHandle<(bool, bool)> = node!(|form.pos.x.node.state() as state, sum.node.error() as error| (state.get() == State::Ready, error.get().is_none()));
    lithia::flush().await;
    assert_eq!((*sum.get(), *state.get()), (13, (true, true)));
    form.count.set(5);
    lithia::testing::settled(&form).await;
    assert_eq!(runs.load(Ordering::SeqCst), 1, "a field it doesn't name reruns nothing");
    form.pos.x.set(3);
    form.pos.y.set(4);
    count.set(20);
    lithia::testing::settled(&form).await;
    lithia::testing::settled(&count).await;
    assert_eq!(*sum.get(), 27);
}

/// Two nodes may swap names, as the names are given to all dependencies at once.
#[lithia::test]
async fn dependencies_may_swap_their_names() {
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(10));
    let difference: DerivedHandle<u32> = node!(|a as b, b as a| a.get() - b.get());
    lithia::flush().await;
    assert_eq!(*difference.get(), 9);
}
