// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BT: a child failed through a parent that recovers is restored without running if its last value still matches
//! its inputs, and runs if not (spec §7.2, §9.2).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};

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
async fn a_node_under_none_goes_on_with_its_run_as_a_parent_fails_and_does_not_rerun() {
    let gate: Arc<watch::Sender<bool>> = Arc::new(watch::channel(true).0);
    let p: SourceHandle<u32> = node!(1);
    let n: SourceHandle<u32> = node!(0);
    let q: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let h: DerivedHandle<u32> = node!(
        async |p, q| {
            runs.fetch_add(1, Ordering::SeqCst);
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
    n.set(1); // `q` fails, and `h` with it, whose run goes on
    lithia::flush().await;
    assert_eq!((*h.get(), *h.node.state().get()), (1, State::Failed));
    gate.send_replace(true);
    lithia::testing::settled(&h).await;
    assert_eq!((*h.get(), *h.node.state().get()), (2, State::Failed));
    n.set(2); // `q` recovers to an equal value
    lithia::flush().await;
    lithia::testing::settled(&h).await;
    assert_eq!((*h.get(), *h.node.state().get(), runs.load(Ordering::SeqCst)), (2, State::Ready, 2));
}

#[lithia::test]
async fn a_node_under_partial_goes_on_with_its_run_as_its_parents_fail_and_does_not_rerun() {
    let gate: Arc<watch::Sender<bool>> = Arc::new(watch::channel(true).0);
    let n: SourceHandle<u32> = node!(1);
    // Fails at 0, and is 2 from 2 on, so it recovers at 3 to the value it had.
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        (*n.get()).min(2)
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child: DerivedHandle<u32> = node!(
        async |parent| {
            runs.fetch_add(1, Ordering::SeqCst);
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
    assert_eq!((*child.get(), *child.node.state().get()), (1, State::Failed));
    gate.send_replace(true);
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), *child.node.state().get()), (2, State::Failed));
    n.set(3);
    lithia::flush().await;
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), *child.node.state().get(), runs.load(Ordering::SeqCst)), (2, State::Ready, 2));
}

#[lithia::test]
async fn a_node_that_had_emitted_as_its_parent_failed_returns_its_value_and_does_not_rerun() {
    let gate: Arc<watch::Sender<bool>> = Arc::new(watch::channel(true).0);
    let n: SourceHandle<u32> = node!(1);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 0, "refused");
        (*n.get()).min(2)
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child: DerivedHandle<u32> = node!(
        async |parent| {
            runs.fetch_add(1, Ordering::SeqCst);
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
    assert_eq!((*child.get(), *child.node.state().get()), (20, State::Failed));
    gate.send_replace(true);
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), *child.node.state().get()), (200, State::Failed));
    n.set(3);
    lithia::flush().await;
    lithia::testing::settled(&child).await;
    assert_eq!((*child.get(), *child.node.state().get(), runs.load(Ordering::SeqCst)), (200, State::Ready, 2));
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
async fn a_disposal_during_its_parents_failure_leaves_a_node_to_be_restored() {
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
    lithia::dispose(&masked); // no change to run on, and under `disposed: MASK` no failure
    lithia::flush().await;
    assert!(child.node.state().get() == State::Failed);
    n.set(2);
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *child.node.state().get()), (1, State::Ready));
}

#[lithia::test]
async fn a_cut_writer_is_restored_if_its_parents_failure_prevented_its_cut_rerun_and_no_input_changed() {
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
    assert_eq!((runs.load(Ordering::SeqCst), *writer.node.state().get()), (1, State::Ready));
}

#[lithia::test]
async fn a_cut_writer_that_reads_what_it_wrote_reruns_once_its_parents_recover() {
    let n: SourceHandle<u32> = node!(0);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let writer: DerivedHandle<u32> = node!(
        |n, parent| {
            let value: u32 = *n.get() + *parent.get();
            if runs.fetch_add(1, Ordering::SeqCst) == 0 {
                n.set(1);
            }
            value
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    assert!(writer.node.state().get() == State::Failed);
    n.set(2);
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *writer.node.state().get(), *writer.get()), (2, State::Ready, 2));
}

/// A write cycle through a failure: a write fails the writer's parent, and a reader of the writer's state takes the
/// write back, in its first poll or a `later` one. The writer's runs, what is left written and the writer's state.
async fn a_cycle_that_fails_its_writers_parent(later: bool) -> (u32, u32, State) {
    let t: SourceHandle<u32> = node!(0);
    let n: SourceHandle<u32> = node!(0);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let counted: Arc<AtomicU32> = runs.clone();
    let writer: DerivedHandle<u32> = node!(
        |t, parent| {
            counted.fetch_add(1, Ordering::SeqCst);
            if *t.get() == 1 {
                n.set(1);
            }
            *parent.get()
        },
        { resilience: NONE },
    );
    let state = writer.node.state();
    let _resetter: DerivedHandle<()> = node!(async |state| {
        let failed: bool = *state.get() == State::Failed;
        if *later {
            tokio::task::yield_now().await;
        }
        if failed {
            n.set(0);
        }
    });
    lithia::flush().await;
    t.set(1);
    lithia::flush().await;
    lithia::testing::settled(&writer).await;
    (runs.load(Ordering::SeqCst), *n.get(), *writer.node.state().get())
}

#[lithia::test]
async fn a_write_cycle_through_a_failure_ends_where_it_began() {
    for later in [false, true] {
        assert_eq!(a_cycle_that_fails_its_writers_parent(later).await, (2, 0, State::Ready), "later: {later}");
    }
}

#[lithia::test]
async fn a_cut_keyed_refresh_runs_once_its_parents_recover() {
    let c: SourceHandle<u32> = node!(0);
    let n: SourceHandle<u32> = node!(0);
    let parent: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let seen: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let labels: Arc<Mutex<Vec<u32>>> = seen.clone();
    // The child's first run has its creator refresh it, so the refresh is cut, and fails its parent.
    let creator: DerivedHandle<Vec<DerivedHandle<u32>>> = node!(|c| {
        let label: u32 = *c.get();
        let labels: Arc<Mutex<Vec<u32>>> = labels.clone();
        vec![node!(
            |parent| {
                labels.lock().unwrap().push(*label);
                if *label == 0 {
                    c.set(1);
                    n.set(1);
                }
                *label + *parent.get()
            },
            { key: 0u8, resilience: NONE },
        )]
    });
    lithia::flush().await;
    let child: DerivedHandle<u32> = creator.get()[0].clone();
    assert!(child.node.state().get() == State::Failed);
    n.set(2); // `parent` recovers to an equal value, which its creator does not read
    lithia::flush().await;
    assert_eq!((seen.lock().unwrap().clone(), *child.get()), (vec![0, 1], 1));
}

/// Opens its gate as it is dropped, as with the future of a run that stopped.
struct OpensOnDrop(Arc<watch::Sender<bool>>);

impl Drop for OpensOnDrop {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

#[lithia::test]
async fn a_node_reruns_if_its_parents_failure_kept_a_cut_rerun_from_taking_over_a_run() {
    let gate = || -> Arc<watch::Sender<bool>> { Arc::new(watch::channel(false).0) };
    let writes: Arc<watch::Sender<bool>> = gate();
    let ends: Arc<watch::Sender<bool>> = gate();
    let fails: Arc<watch::Sender<bool>> = gate();
    let writing: Arc<watch::Sender<bool>> = gate();
    let stopped: Arc<watch::Sender<bool>> = gate();
    let failing: Arc<watch::Sender<bool>> = gate();
    let holding: Arc<watch::Sender<bool>> = gate();
    let (lets_go, held): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    let held: Arc<Mutex<mpsc::Receiver<()>>> = Arc::new(Mutex::new(held));
    let x: SourceHandle<u32> = node!(0);
    let n: SourceHandle<u32> = node!(0);
    let m: SourceHandle<u32> = node!(0);
    let z: SourceHandle<u32> = node!(0);
    // Reads `m` and stays as it is.
    let echo: DerivedHandle<u32> = node!(|m| {
        let _read: u32 = *m.get();
        0
    });
    let parent: DerivedHandle<u32> = node!(async |n| {
        if *n.get() > 0 {
            failing.send_replace(true);
            opened(fails).await;
            panic!("refused");
        }
        0
    });
    // Its run for 1 stays in its only poll, so `writer`, which waits for every parent, starts nothing meanwhile.
    let slow: DerivedHandle<u32> = node!(|z| {
        if *z.get() > 0 {
            holding.send_replace(true);
            tokio::task::block_in_place(|| held.lock().unwrap().recv()).expect("sent by the test");
        }
        0
    });
    // Its run for 1 writes `m`, which it reads through `echo`: the cut rerun that brings supersedes it.
    let writer: DerivedHandle<u32> = node!(
        async |x, echo, parent, slow| {
            let value: u32 = *x.get() + *echo.get() + *parent.get() + *slow.get();
            if value == 1 {
                let _stops: OpensOnDrop = OpensOnDrop(stopped.clone());
                writing.send_replace(true);
                opened(writes).await;
                m.set(1);
                opened(ends).await;
            }
            value
        },
        { resilience: NONE, batches: WHOLE },
    );
    lithia::flush().await;
    x.set(1);
    opened(&writing).await;
    n.set(1);
    opened(&failing).await;
    z.set(1);
    opened(&holding).await;
    writes.send_replace(true);
    opened(&stopped).await; // the superseded run has ended, and the one in its place has yet to start
    fails.send_replace(true);
    lithia_test::until(|| *parent.node.state().get() == State::Failed).await;
    lets_go.send(()).expect("`slow` waits for it");
    lithia::flush().await;
    lithia::testing::settled(&writer).await;
    assert!(writer.node.state().get() == State::Failed);
    ends.send_replace(true);
    n.set(0); // `parent` recovers to an equal value
    lithia::flush().await;
    lithia::testing::settled(&writer).await;
    assert_eq!((*writer.get(), *writer.node.state().get()), (1, State::Ready));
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
