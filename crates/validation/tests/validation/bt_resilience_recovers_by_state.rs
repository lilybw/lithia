// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BT: a child failed through a parent that recovers unchanged is restored without running, unless the failure
//! left it no last run: it stopped a run, prevented an owed one, or found the child panicked (spec §7.2, §9.2).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, State, node};
use tokio::sync::watch;

/// Waits until `gate` is open.
async fn opened(gate: &watch::Sender<bool>) {
    let mut receiver: watch::Receiver<bool> = gate.subscribe();
    receiver.wait_for(|open: &bool| *open).await.expect("the sender outlives the wait");
}

#[lithia::test]
async fn case_bt_resilience_recovers_by_state() {
    let n: SourceHandle<i32> = node!(1);
    let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get(), { equals: lithia::eq });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let strict: DerivedHandle<i32> = node!(
        |inv| {
            runs.fetch_add(1, Ordering::SeqCst);
            *inv.get() + 1
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    n.set(0); // `inv` fails, and `strict` with it, without running
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Failed);
    n.set(1); // `inv` recovers to an equal value: only its state changed
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Ready);
    assert_eq!((*strict.get(), runs.load(Ordering::SeqCst)), (101, 1));
}

#[lithia::test]
async fn a_node_under_none_reruns_if_the_failure_stopped_its_run() {
    let gate: Arc<watch::Sender<bool>> = Arc::new(watch::channel(true).0);
    let p: SourceHandle<u32> = node!(1);
    let n: SourceHandle<u32> = node!(0);
    let q: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let h: DerivedHandle<u32> = node!(
        async |p, q| {
            let value: u32 = *p.get() + *q.get();
            opened(gate).await;
            value
        },
        { resilience: NONE },
    );
    lithia::testing::settled(&h).await;
    gate.send_replace(false);
    p.set(2);
    lithia::flush().await; // the run for 2 is in flight
    n.set(1); // `q` fails, and `h` with it, which stops the run
    lithia::flush().await;
    lithia::testing::settled(&h).await; // the stopped run has ended, and nothing runs in its place
    assert!(h.node.state().get() == State::Failed);
    gate.send_replace(true);
    n.set(2); // `q` recovers to an equal value
    lithia::flush().await;
    lithia::testing::settled(&h).await;
    assert_eq!((*h.get(), *h.node.state().get()), (2, State::Ready));
}

#[lithia::test]
async fn a_node_under_partial_reruns_if_the_failure_stopped_its_run() {
    let gate: Arc<watch::Sender<bool>> = Arc::new(watch::channel(true).0);
    let n: SourceHandle<u32> = node!(1);
    // Fails at 0, and is 2 from 2 on, so it recovers at 3 to the value it had.
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        (*n.get()).min(2)
    });
    let child: DerivedHandle<u32> = node!(
        async |parent| {
            let value: u32 = *parent.get();
            opened(gate).await;
            value
        },
        { resilience: PARTIAL },
    );
    lithia::testing::settled(&child).await;
    gate.send_replace(false);
    n.set(2);
    lithia::flush().await;
    n.set(0); // the only parent fails
    lithia::flush().await;
    lithia::testing::settled(&child).await; // the stopped run has ended, and nothing runs in its place
    assert!(child.node.state().get() == State::Failed);
    gate.send_replace(true);
    n.set(3);
    lithia::flush().await;
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), *child.node.state().get()), (2, State::Ready));
}

#[lithia::test]
async fn a_node_reruns_if_the_failure_stopped_a_run_that_had_emitted() {
    let gate: Arc<watch::Sender<bool>> = Arc::new(watch::channel(true).0);
    let n: SourceHandle<u32> = node!(1);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        (*n.get()).min(2)
    });
    let child: DerivedHandle<u32> = node!(
        async |parent| {
            let value: u32 = *parent.get();
            emit { node: value * 10 };
            opened(gate).await;
            value * 100
        },
        { resilience: NONE },
    );
    lithia::testing::settled(&child).await;
    gate.send_replace(false);
    n.set(2);
    lithia::flush().await;
    assert_eq!(*child.get(), 20);
    n.set(0);
    lithia::flush().await;
    lithia::testing::settled(&child).await; // the stopped run has ended, and nothing runs in its place
    assert!(child.node.state().get() == State::Failed);
    gate.send_replace(true);
    n.set(3);
    lithia::flush().await;
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), *child.node.state().get()), (200, State::Ready));
}

#[lithia::test]
async fn a_node_reflowed_while_its_parent_is_failed_reruns_once_it_recovers() {
    let n: SourceHandle<u32> = node!(1);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        1
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child: DerivedHandle<u32> = node!(
        |parent| {
            runs.fetch_add(1, Ordering::SeqCst);
            *parent.get()
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    n.set(0);
    lithia::flush().await;
    lithia::reflow(&child); // asked for while the parent keeps the child from running
    lithia::flush().await;
    assert!(child.node.state().get() == State::Failed);
    n.set(2); // `parent` recovers to an equal value
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *child.node.state().get()), (2, State::Ready));
}

#[lithia::test]
async fn a_node_reruns_if_its_parents_failure_prevented_the_rerun_a_disposal_asks_for() {
    let n: SourceHandle<u32> = node!(1);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        1
    });
    let masked: SourceHandle<u32> = node!(1, { disposed: MASK });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child: DerivedHandle<u32> = node!(
        |parent, masked| {
            runs.fetch_add(1, Ordering::SeqCst);
            *parent.get() + *masked.get()
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    n.set(0);
    lithia::flush().await;
    lithia::dispose(&masked); // its survivors rerun, but `parent` keeps this one from it
    lithia::flush().await;
    assert!(child.node.state().get() == State::Failed);
    n.set(2);
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *child.node.state().get()), (2, State::Ready));
}

#[lithia::test]
async fn a_cut_writer_reruns_if_its_parents_failure_prevented_its_cut_rerun() {
    let n: SourceHandle<u32> = node!(0);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    // Its first run fails its own parent: it is cut on that write, and the rerun the cut brings never runs.
    let writer: DerivedHandle<u32> = node!(
        |parent| {
            if runs.fetch_add(1, Ordering::SeqCst) == 0 {
                n.set(1);
            }
            *parent.get()
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    assert!(writer.node.state().get() == State::Failed);
    n.set(2); // `parent` recovers to an equal value
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *writer.node.state().get()), (2, State::Ready));
}

#[lithia::test]
async fn a_node_under_none_reruns_if_it_had_panicked_when_its_parent_failed() {
    let a: SourceHandle<u32> = node!(1);
    let n: SourceHandle<u32> = node!(0);
    let q: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let h: DerivedHandle<u32> = node!(
        |a, q| {
            runs.fetch_add(1, Ordering::SeqCst);
            assert!(*a.get() != 2, "own");
            *a.get() + *q.get()
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    a.set(2); // `h` panics
    lithia::flush().await;
    n.set(1); // `q` fails, and `h` by it
    lithia::flush().await;
    n.set(2); // `q` recovers to an equal value, and `a` still refuses `h`
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *h.node.state().get()), (3, State::Failed));
}

#[lithia::test]
async fn a_node_under_partial_reruns_if_it_had_panicked_when_its_parent_failed() {
    let n: SourceHandle<u32> = node!(1);
    // Fails at 0, and is 2 from 2 on, so it recovers at 3 to the value it had.
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        (*n.get()).min(2)
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child: DerivedHandle<u32> = node!(
        |parent| {
            runs.fetch_add(1, Ordering::SeqCst);
            assert!(*parent.get() != 2, "own");
            *parent.get()
        },
        { resilience: PARTIAL },
    );
    lithia::flush().await;
    n.set(2); // `child` panics
    lithia::flush().await;
    n.set(0); // the only parent fails
    lithia::flush().await;
    n.set(3); // and recovers to the value that refuses `child`
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *child.node.state().get()), (3, State::Failed));
}
