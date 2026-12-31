// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AR: a node disposed while its body runs (spec §10.1, §12).

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::until;

use crate::common::bump;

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
