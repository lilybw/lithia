// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: emits as items, supersession, status, lifetimes and options per output (spec §3.7, §7.6).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{Changes, DerivedNode, SourceNode, Status, node};
use tokio::sync::Notify;

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

#[lithia::test]
async fn a_synchronous_run_publishes_its_emits_as_one_item() {
    let n: SourceNode<u32> = node!(1);
    let b = node!(|n| (a) {
        emit { a: *n.get() };
        emit { a: *n.get() * 10 };
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _reader: DerivedNode<()> = node!(|b.a| seen.lock().unwrap().push(*b.a.get()));
    lithia::flush().await;
    n.set(2);
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), vec![10, 20], "the last emit of a run, once per run");
}

#[lithia::test]
async fn a_reader_of_the_node_and_an_output_sees_each_run_whole() {
    let n: SourceNode<u32> = node!(1);
    let b = node!(|n| (twice) {
        emit { twice: *n.get() * 2 };
        *n.get()
    });
    let pairs: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let _reader: DerivedNode<()> = node!(|b, b.twice| pairs.lock().unwrap().push((*b.get(), *b.twice.get())));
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
    let n: SourceNode<u32> = node!(0);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let b = node!(async |n| (out { init: 0u32 }) {
        let v: u32 = *n.get();
        if v == 1 {
            gate.notified().await;
        }
        emit { out: v };
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let _reader: DerivedNode<()> = node!(|b.out| seen.lock().unwrap().push(*b.out.get()));
    lithia::test::settled(&b.out).await;
    n.set(1); // this run waits on the gate
    lithia::flush().await;
    n.set(2); // and is superseded
    lithia::test::settled(&b.out).await;
    gate.notify_waiters();
    lithia::flush().await;
    assert_eq!(*b.out.get(), 2);
    assert!(!seen.lock().unwrap().contains(&1), "the superseded run's emit never publishes");
}

#[lithia::test]
async fn an_async_body_publishes_each_emit_as_a_yield_would() {
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let fed = node!((last { init: 0u32 }) async move {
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

#[lithia::test]
async fn an_outputs_equals_decides_whether_it_changed() {
    let n: SourceNode<u32> = node!(1);
    let b = node!(|n| (tens { equals: |a: &u32, b: &u32| a / 10 == b / 10 }) {
        emit { tens: *n.get() };
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let _reader: DerivedNode<u32> = node!(|b.tens| {
        runs.fetch_add(1, Ordering::SeqCst);
        *b.tens.get()
    });
    lithia::flush().await;
    n.set(7); // equal by tens: nothing changes
    lithia::flush().await;
    assert_eq!((count(&runs), *b.tens.get()), (1, 1));
    n.set(12);
    lithia::flush().await;
    assert_eq!((count(&runs), *b.tens.get()), (2, 12));
}

#[lithia::test]
async fn outputs_chain_through_nodes_with_outputs() {
    let n: SourceNode<u32> = node!(3);
    let first = node!(|n| (low, high) { emit { low: *n.get() % 10, high: *n.get() / 10 } });
    let second = node!(|first.low| (doubled) { emit { doubled: *first.low.get() * 2 } });
    let third: DerivedNode<u32> = node!(|second.doubled| *second.doubled.get() + 1);
    lithia::flush().await;
    assert_eq!(*third.get(), 7);
    n.set(14);
    lithia::flush().await;
    assert_eq!((*first.high.get(), *third.get()), (1, 9));
}

#[lithia::test]
async fn an_output_keeps_its_node_alive() {
    let n: SourceNode<u32> = node!(1);
    let low: DerivedNode<u32> = {
        let b = node!(|n| (low) { emit { low: *n.get() % 10 } });
        b.low.clone()
    };
    let reader: DerivedNode<u32> = {
        let c = node!(|n| (tens) { emit { tens: *n.get() / 10 } });
        node!(|c.tens| *c.tens.get())
    };
    n.set(25);
    lithia::flush().await;
    assert_eq!((*low.get(), *reader.get()), (5, 2));
}

#[lithia::test]
async fn outputs_share_their_nodes_status() {
    let n: SourceNode<u32> = node!(1);
    let b = node!(|n| (a, c) {
        assert!(*n.get() != 0, "zero");
        emit { a: *n.get(), c: *n.get() };
    });
    lithia::flush().await;
    assert!(matches!(lithia::status(&b.a), Status::Ready));
    n.set(0);
    lithia::flush().await;
    assert!(matches!(lithia::status(&b.a), Status::Failed(_)));
    assert!(matches!(lithia::status(&b.c), Status::Failed(_)));
    n.set(2); // a later run recovers every output
    lithia::flush().await;
    assert!(matches!(lithia::status(&b.c), Status::Ready));
    lithia::dispose(&b);
    assert!(matches!(lithia::status(&b.a), Status::Ghost));
    assert!(matches!(lithia::status(&b.c), Status::Ghost));
}

#[lithia::test]
async fn a_write_after_creation_replaces_the_creation_emit() {
    // The creation run's emits are the outputs' first values (spec §3.7 form 2), so a write after it wins.
    let s = node!((x { init: 0u32 }) { emit { x: 1 } });
    s.x.set(5);
    lithia::flush().await;
    assert_eq!(*s.x.get(), 5);
}

#[lithia::test]
async fn a_source_output_offers_the_views_a_source_node_does() {
    let s = node!((x { init: 0u32 }, label { init: String::new() }) {
        emit { x: 1, label: "one".to_string() };
    });
    s.x.setter().set(2);
    s.label.modify(|l: &mut String| l.push('!'));
    assert_eq!((*s.x.accessor().get(), s.label.get().as_str()), (2, "one!"));
}
