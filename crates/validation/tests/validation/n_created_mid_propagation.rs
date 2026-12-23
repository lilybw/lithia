// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case N: node created mid-propagation: it runs once, with its parents settled (spec §7.1, §7.2).

use std::sync::{Arc, Mutex, mpsc};

use lithia::{DerivedHandle, SourceHandle, node};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn case_n_created_mid_propagation() {
    // The bodies wait on the test, never on each other (spec §11). `slow` lives on a runtime of its
    // own, so neither body's run waits in a task behind the other's.
    let other: Other =
        Other(Some(tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap()));
    let (started_tx, mut started_rx): (UnboundedSender<()>, UnboundedReceiver<()>) = unbounded_channel();
    let (made_tx, mut made_rx): (UnboundedSender<()>, UnboundedReceiver<()>) = unbounded_channel();
    let (slow_tx, slow_rx): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    let (make_tx, make_rx): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    let slow_rx: Arc<Mutex<mpsc::Receiver<()>>> = Arc::new(Mutex::new(slow_rx));
    let make_rx: Arc<Mutex<mpsc::Receiver<()>>> = Arc::new(Mutex::new(make_rx));
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<i32> = node!(1);
    let slow: DerivedHandle<i32> = {
        let _entered: tokio::runtime::EnterGuard<'_> = other.0.as_ref().unwrap().enter();
        node!(|a| {
            started_tx.send(()).unwrap();
            // Still running while `m` is created; blocking hands the worker's queue on.
            tokio::task::block_in_place(|| slow_rx.lock().unwrap().recv().unwrap());
            *a.get()
        })
    };
    let holder: SourceHandle<Option<DerivedHandle<i32>>> = node!(None);
    let m_runs: SourceHandle<u32> = node!(0);
    let _maker: DerivedHandle<()> = node!(|a| {
        let _ = a.get();
        tokio::task::block_in_place(|| make_rx.lock().unwrap().recv().unwrap());
        holder.set(Some(node!(|slow| {
            m_runs.update(|n: &u32| n + 1);
            *slow.get() + 1
        })));
        made_tx.send(()).unwrap();
    });
    started_rx.recv().await.unwrap(); // `slow`'s first run is in flight
    make_tx.send(()).unwrap();
    made_rx.recv().await.unwrap(); // `_maker` has created `m` meanwhile
    slow_tx.send(()).unwrap();
    lithia::flush().await;
    let m: DerivedHandle<i32> = (*holder.get()).clone().expect("set by _maker");
    assert_eq!(*m.get(), 2);
    assert_eq!(*m_runs.get(), 1, "`m`'s entry waited on `slow`'s in-flight run, so `m` ran once, after it");
    drop((a, slow, holder, m_runs, _maker, m));
    assert_eq!(lithia::testing::live_nodes().await, base); // nothing holds itself
}

/// A second runtime, shut down without blocking when dropped within the test's own.
struct Other(Option<tokio::runtime::Runtime>);

impl Drop for Other {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}
