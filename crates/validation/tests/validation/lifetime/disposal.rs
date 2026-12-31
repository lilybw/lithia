// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Disposed nodes and what is left of them.

use std::sync::{Arc, Mutex};

use lithia::{Accessor, DerivedHandle, Setter, SourceHandle, State, node};
use lithia_test::until;

use crate::common::bump;

/// Case F: ghosts, and the views of a disposed node (spec §10.5).
#[lithia::test]
async fn case_f_ghosts_and_views() {
    let s: SourceHandle<i32> = node!(1);
    let reader: Accessor<i32> = s.accessor();
    let writer: Setter<i32> = s.setter();
    let t: SourceHandle<i32> = node!(5, { disposed: MASK });
    let child: DerivedHandle<i32> = node!(|s| *s.get() * 2);
    // node!(|writer| 0) would not compile: `Setter` does not implement `Readable`
    lithia::flush().await;

    lithia::dispose(&s);
    lithia::dispose(&s); // second disposal does nothing
    assert!(reader.try_get().is_err());
    assert!(writer.try_set(2).is_err());
    lithia::flush().await;
    assert_eq!(*child.get(), 2); // it keeps its value, a constant now

    lithia::dispose(&t);
    assert_eq!(*t.get(), 5); // latest value stays readable
    assert!(t.try_set(6).is_err()); // writes fail under every policy
}

/// Case AC: a ghost with a surviving child (spec §10.4).
#[lithia::test]
async fn case_ac_ghost_with_a_surviving_child() {
    let kept: SourceHandle<i32> = node!(1);
    let doomed: SourceHandle<i32> = node!(10, { disposed: PEND });
    let both: DerivedHandle<i32> = node!(|kept, doomed| *kept.get() + *doomed.get());
    lithia::flush().await;
    lithia::dispose(&doomed); // `both` survives through `kept` (spec §10.4)
    lithia::flush().await;
    assert!(doomed.node.state().get() == State::Pending); // `PEND` shows a parent pending forever
    kept.set(2);
    lithia::flush().await;
    assert_eq!(*both.get(), 12); // the ghost still reads its last value
    assert!(both.node.state().get() == State::Ready); // a pending parent fails nobody
}

/// Case AR: a node disposed while its body runs (spec §10.1, §12).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn case_ar_creations_under_a_disposed_body() {
    let (go_tx, go_rx): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let (in_tx, in_rx): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let go_rx: Arc<Mutex<std::sync::mpsc::Receiver<()>>> = Arc::new(Mutex::new(go_rx));
    let free_runs: SourceHandle<u32> = node!(0);
    let held_runs: SourceHandle<u32> = node!(0);
    let slot: SourceHandle<Option<DerivedHandle<()>>> = node!(None);
    let k: SourceHandle<u32> = node!(1);
    let body: DerivedHandle<()> = node!(|k| {
        let _ = k.get();
        let _ = in_tx.send(());
        let _ = go_rx.lock().unwrap().recv(); // blocks until the test has disposed the node
        node!(|k| {
            let _ = k.get();
            free_runs.update(bump);
        });
        slot.set(Some(node!(|k| {
            let _ = k.get();
            held_runs.update(bump);
        })));
    });
    tokio::task::spawn_blocking(move || in_rx.recv()).await.unwrap().unwrap();
    lithia::dispose(&body);
    go_tx.send(()).unwrap();
    until(|| slot.get().is_some()).await; // the torn-down run's write still applies
    lithia::flush().await; // returns: the held creation was seeded
    // Its maker is gone: held or not, each is a node like any other, which `k` keeps.
    until(|| (*free_runs.get(), *held_runs.get()) == (1, 1)).await;
    k.set(2);
    until(|| (*free_runs.get(), *held_runs.get()) == (2, 2)).await;
}

/// Case BO: a new child of a ghost runs once, as it is written; with only ghosts for parents, it is a constant after
/// that (spec §10.5).
#[lithia::test]
async fn case_bo_new_children_of_ghosts() {
    let frozen: SourceHandle<i32> = node!(5, { disposed: MASK });
    let doomed: SourceHandle<i32> = node!(7); // `disposed: FAIL`, the default
    let k: SourceHandle<i32> = node!(2);
    lithia::dispose(&frozen);
    lithia::dispose(&doomed);
    let late: DerivedHandle<i32> = node!(|frozen, k| *frozen.get() * *k.get());
    let strict: DerivedHandle<i32> = node!(|doomed, k| *k.get(), { resilience: NONE });
    let orphan: DerivedHandle<i32> = node!(|frozen| *frozen.get());
    lithia::flush().await;
    assert_eq!(*late.get(), 10); // the ghost's last value, frozen
    assert_eq!(strict.node.state().get(), State::Failed);
    match &*strict.node.error().get() {
        Some(failure) => assert_eq!(failure.causes[0].message, "parent disposed"),
        None => panic!("a failed node holds its failure"),
    }
    assert_eq!((*orphan.get(), *orphan.node.state().get()), (5, State::Ready));
    assert!(orphan.changes().next().await.is_none()); // a constant
}
