// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What an emit does, where and when it may be written.

use std::sync::atomic::AtomicU32;
use std::sync::{Arc, LazyLock, Mutex};

use lithia::{Changes, DerivedHandle, SourceHandle, State, StateReader, node};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::common::{counter, runs};

/// Holds the body until the case has seen its output pending beside a `Ready` host-node.
static GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Case CQ: an output's first emit moves its state from `Pending` to `Ready`, whatever its host-node's state, so a
/// reader of the output's state reruns then (spec §3.4, §3.7 rule 5).
#[lithia::test]
async fn case_cq_first_emit_moves_state() {
    let n: SourceHandle<u32> = node!(42);
    let host = node!(|n| (len) {
        emit { node: true };
        GATE.notified().await;
        emit { len: *n.get() };
    });
    let ready: DerivedHandle<bool> = node!(|host.len.node.state() as state| *state.get() == State::Ready);
    lithia::flush().await;
    assert_eq!(*host.node.state().get(), State::Ready, "the body gave the host-node its value");
    assert_eq!(*host.len.node.state().get(), State::Pending);
    assert!(!*ready.get());
    GATE.notify_one();
    lithia::testing::settled(&host).await;
    assert_eq!((*host.len.get(), *host.len.node.state().get()), (42, State::Ready));
    assert!(*ready.get(), "the first emit reran the reader of the output's state");
}

/// Case L: an emit before an await publishes when the poll suspends there, and the output is `Ready` while its run
/// goes on (spec §3.7, §8).
#[lithia::test]
async fn case_l_emit_before_await() {
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let gate: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(Some(rx)));
    let url: SourceHandle<String> = node!("a".to_string());
    let page = node!(async |url| status {
        emit { status: "loading".to_string() };
        let rx: Option<oneshot::Receiver<()>> = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            rx.await.ok();
        }
        emit { status: format!("done: {}", url.get()) };
    });
    lithia::flush().await; // runs until the body waits on the gate
    assert_eq!(page.status.get().as_str(), "loading"); // the first emit published as the poll suspended
    assert!(page.status.node.state().get() == State::Ready); // Ready, though the run continues
    tx.send(()).unwrap();
    lithia::testing::settled(&page).await;
    assert_eq!(page.status.get().as_str(), "done: a");
}

/// Whether `id` is known, as a networked lookup would say.
async fn known(id: u32) -> bool {
    assert!(id != 13, "the lookup failed");
    id.is_multiple_of(2)
}

/// Case CS: a run that emits nothing leaves its node's value as it was and completes, so a body is a filter: a lookup
/// decides whether its parent's change goes any further, and a failure ends with the next run (spec §3.6).
#[lithia::test]
async fn case_cs_run_that_emits_nothing_is_a_filter() {
    let id: SourceHandle<u32> = node!(2);
    let admitted: DerivedHandle<u32> = node!(|id| {
        if known(*id.get()).await {
            emit { node: *id.get() }
        }
    });
    let shown: Arc<AtomicU32> = counter();
    let _page: DerivedHandle<()> = node!(|admitted| {
        admitted.get();
        shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    lithia::testing::settled(&admitted).await;
    assert_eq!((*admitted.get(), runs(&shown)), (2, 1));

    id.set(3); // filtered: the value stays, and nothing downstream runs
    lithia::testing::settled(&admitted).await;
    assert_eq!((*admitted.get(), runs(&shown)), (2, 1));
    assert!(admitted.node.state().get() == State::Ready); // the run completed

    id.set(13); // a failure
    lithia::testing::settled(&admitted).await;
    assert!(admitted.node.state().get() == State::Failed);
    id.set(5); // a run that emits nothing is a success: it clears the failure
    lithia::testing::settled(&admitted).await;
    assert!(admitted.node.state().get() == State::Ready && admitted.node.error().get().is_none());

    id.set(4);
    lithia::testing::settled(&admitted).await;
    assert_eq!((*admitted.get(), runs(&shown)), (4, 2));
}

/// Case CT: an async block that emits its node's own value is a feed of it: each emit is an item, `Ready` at the first
/// while the block goes on, and only a write from outside stops the block, with outputs or without (spec §3.6, §8).
#[lithia::test]
async fn case_ct_block_feeds_its_own_node() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let level: SourceHandle<u32> = node!(async move {
        while let Some(x) = rx.recv().await {
            emit { node: x }
        }
    });
    assert!(level.node.state().get() == State::Pending); // nothing emitted yet
    let mut updates: Changes<u32> = level.changes();
    assert_eq!(updates.next().await.map(|value: lithia::Ref<u32>| *value), Some(0));
    let mut states: StateReader = level.node.state();
    for x in [3, 5, 8] {
        tx.send(x).unwrap();
        assert_eq!(updates.next().await.map(|value: lithia::Ref<u32>| *value), Some(x)); // its emits do not stop it
        // `Ready` from the first emit on, once its poll has released it (spec §3.4).
        while level.node.state().get() != State::Ready {
            states.next().await;
        }
    }
    level.set(100); // a write from outside does, and its receiver goes with it
    tx.closed().await;
    lithia::testing::settled(&level).await;
    assert_eq!(*level.get(), 100);
    assert!(tx.send(9).is_err());
}

#[lithia::test]
async fn case_ct_a_block_with_outputs_stops_too_and_its_outputs_keep_their_values() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let level = node!((peak: u32) async move {
        while let Some(x) = rx.recv().await {
            emit { node: x, peak: x };
        }
    });
    tx.send(4).unwrap();
    let mut peaks: Changes<u32> = level.peak.changes();
    while peaks.next().await.map(|value: lithia::Ref<u32>| *value) != Some(4) {}
    level.peak.set(6); // a write to an output stops nothing
    lithia::flush().await;
    assert!(!tx.is_closed());
    level.node.set(100); // one to the node's own value stops the block
    tx.closed().await;
    lithia::testing::settled(&level).await;
    assert_eq!((*level.node.get(), *level.peak.get()), (100, 6));
}

/// Case CU: an emit is a write by the run of the body it is written in: a closure of the body called in it writes its
/// node, and one carried into another body is refused, changing neither node (spec §3.6).
#[lithia::test]
async fn case_cu_an_emit_writes_the_node_of_the_body_it_is_written_in() {
    let id: SourceHandle<u32> = node!(1);
    let own: DerivedHandle<u32> = node!(|id| {
        let publish = |value: u32| emit { node: value };
        let inner: SourceHandle<u32> = node!({ emit { node: 7 } }); // a body of its own
        publish(*id.get() + *inner.get());
    });
    lithia::testing::settled(&own).await;
    assert_eq!(*own.get(), 8);
    let carried: DerivedHandle<u32> = node!(|id| {
        let publish = |value: u32| emit { node: value };
        let _inner = node!((a: u32) {
            emit { a: 1, node: 2u32 };
            publish(*id.get()); // written in the outer body, called in this one
        });
    });
    lithia::testing::settled(&carried).await;
    assert!(carried.node.state().get() == State::Failed);
    assert_eq!(*carried.get(), 0);
    let error: std::sync::Arc<lithia::Failure> = (*carried.node.error().get()).clone().expect("the run failed");
    assert!(error.message.contains(&format!("written in the body at {}", carried.node.site())), "{}", error.message);
    assert!(error.message.contains("ran inside the body at"), "{}", error.message);
}

/// Case CW: futures of one emit whose values are there at once reach a reader of both in one run, and one that isn't
/// ready is `Pending` meanwhile and holds neither back (spec §3.6, §7.3).
#[lithia::test]
async fn case_cw_values_there_at_once_reach_a_reader_together() {
    let gate: Arc<Notify> = Arc::default();
    let opened: Arc<Notify> = gate.clone();
    let id: SourceHandle<u32> = node!(1);
    let host = node!(|id| (tens: u32, hundreds: u32, fetched: u32) {
        let id: u32 = *id.get();
        let gate: Arc<Notify> = gate.clone();
        emit {
            fetched: async move {
                gate.notified().await;
                id * 1000
            },
            tens: async move { id * 10 },
            hundreds: async move { id * 100 },
        };
    });
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let pairs: Arc<Mutex<Vec<(u32, u32)>>> = seen.clone();
    let _reader: DerivedHandle<()> = node!(|host.tens, host.hundreds| {
        pairs.lock().unwrap().push((*host.tens.get(), *host.hundreds.get()));
    });
    lithia::flush().await;
    id.set(2);
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), [(10, 100), (20, 200)]); // one run for both, each time
    assert_eq!((*host.fetched.get(), *host.fetched.node.state().get()), (0, State::Pending));
    opened.notify_one();
    lithia::testing::settled(&host).await;
    assert_eq!((*host.fetched.get(), *host.fetched.node.state().get()), (2000, State::Ready));
}
