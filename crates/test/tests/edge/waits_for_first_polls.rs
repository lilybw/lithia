// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A window that waits for the first poll of a node's load, while the node is brought to run in it again (spec §7.2).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::until;

/// The side of a gate a body holds at: the first to come waits there until the test opens it.
#[derive(Clone)]
pub(crate) struct Hold(Arc<Mutex<Option<BodyEnds>>>);

/// A body's ends of a gate's channels.
struct BodyEnds {
    arrives: mpsc::Sender<()>,
    opened: mpsc::Receiver<()>,
}

impl Hold {
    pub(crate) fn hold(&self) {
        let Some(BodyEnds { arrives, opened }) = self.0.lock().unwrap().take() else { return };
        // The task this worker woke last would wait behind it; a newer one lets another worker take that.
        drop(tokio::spawn(async {}));
        arrives.send(()).unwrap();
        let _ = opened.recv();
    }
}

/// The test's side of a gate.
pub(crate) struct Gate {
    arrival: mpsc::Receiver<()>,
    opening: mpsc::Sender<()>,
}

impl Gate {
    /// Blocks the thread, not yielding, until a body is held.
    fn wait(&self) {
        self.arrival.recv_timeout(Duration::from_secs(10)).expect("a body comes to the gate");
    }

    pub(crate) fn open(&self) {
        self.opening.send(()).unwrap();
    }
}

pub(crate) fn gate() -> (Hold, Gate) {
    let (arrives, arrival): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    let (opening, opened): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    (Hold(Arc::new(Mutex::new(Some(BodyEnds { arrives, opened })))), Gate { arrival, opening })
}

/// A handle no window is framed through, so a write by it is known to none before it is made.
fn hidden(source: &SourceHandle<u32>) -> Arc<Mutex<SourceHandle<u32>>> {
    Arc::new(Mutex::new(source.clone()))
}

/// Writes ten times `x` to `y0`, held first as `x` is 2.
fn writes_ten_times(x: &SourceHandle<u32>, y0: &SourceHandle<u32>, held: Hold) -> DerivedHandle<()> {
    let (x, y0): (SourceHandle<u32>, Arc<Mutex<SourceHandle<u32>>>) = (x.clone(), hidden(y0));
    node!(|x| {
        if *x.get() == 2 {
            held.hold();
        }
        y0.lock().unwrap().set(*x.get() * 10);
    })
}

/// Sets `x` to 2 and delivers it only once another task's write of `z` has a run read it and hand over a load that is in
/// its first poll. Returns with `y0` written in the window of `x`, and what reads it held.
async fn delivers_x_during_a_first_poll(
    (x, z): (&SourceHandle<u32>, &SourceHandle<u32>),
    (load, writer, reader): (&Gate, &Gate, &Gate),
) {
    x.set(2);
    let z: SourceHandle<u32> = z.clone();
    drop(tokio::spawn(async move {
        z.set(1);
        lithia::flush().await;
    }));
    load.wait();
    tokio::task::yield_now().await; // Delivers `x`.
    writer.wait();
    writer.open();
    reader.wait();
}

/// A run that serves a window waiting for the first poll of an earlier run's load takes over what waits there, so that
/// what a later run changes in that window reaches the readers (spec §7.2).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_run_takes_over_what_waits_for_the_first_poll_of_an_earlier_run_s_load() {
    let (x, z): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
    let (y0, y1): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(0));
    let ((hold_load, load), (hold_writer, writer), (hold_reader, reader)) = (gate(), gate(), gate());
    let _writer: DerivedHandle<()> = writes_ten_times(&x, &y0, hold_writer);
    // Set by the run that suspends, once it is polled again and so has released its window.
    let suspended: Arc<AtomicBool> = Arc::default();
    let host = {
        let suspended: Arc<AtomicBool> = suspended.clone();
        node!(|x, z, y0, y1| (a: u32, b: u32) {
            let v: u32 = *x.get() * 10_000 + *z.get() * 1_000 + *y0.get() * 10 + *y1.get();
            let (held, suspended): (Hold, Arc<AtomicBool>) = (hold_load.clone(), suspended.clone());
            emit { b: v };
            if v == 21_111 {
                emit { a: async move {
                    held.hold();
                    v
                } };
            } else if v == 21_211 {
                tokio::task::yield_now().await;
                suspended.store(true, Ordering::SeqCst);
                std::future::pending::<()>().await;
            }
        })
    };
    let _reader: DerivedHandle<u32> = {
        let y1: Arc<Mutex<SourceHandle<u32>>> = hidden(&y1);
        node!(|y0| {
            if *y0.get() == 20 {
                hold_reader.hold();
            }
            y1.lock().unwrap().set(*y0.get() + 1);
            *y0.get()
        })
    };
    let seen: Arc<AtomicU32> = Arc::default();
    let _sees: DerivedHandle<()> = {
        let seen: Arc<AtomicU32> = seen.clone();
        node!(|host.b| seen.store(*host.b.get(), Ordering::SeqCst))
    };
    lithia::testing::settled(&x).await;

    delivers_x_during_a_first_poll((&x, &z), (&load, &writer, &reader)).await;
    // A run has served the window and suspended.
    until(|| suspended.load(Ordering::SeqCst)).await;
    reader.open(); // Its write to `y1` brings another run, in the same window.
    tokio::time::timeout(Duration::from_secs(10), until(|| seen.load(Ordering::SeqCst) == 21_221))
        .await
        .expect("the reader of `b` sees what that run emits, the load still in its first poll");
    load.open();
    lithia::testing::settled(&x).await;
}

/// The end of a load's first poll folds what waited for it into the entry the node has open again for that window,
/// rather than releasing the node's children ahead of the run to come (spec §7.2).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_first_poll_that_ends_as_its_node_waits_again_leaves_the_release_to_the_run_to_come() {
    let (x, z): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
    let y0: SourceHandle<u32> = node!(0);
    let ((hold_load, load), (hold_writer, writer), (hold_memo, memo)) = (gate(), gate(), gate());
    let _writer: DerivedHandle<()> = writes_ten_times(&x, &y0, hold_writer);
    let held_up: DerivedHandle<u32> = node!(|y0| {
        if *y0.get() == 20 {
            hold_memo.hold();
        }
        *y0.get()
    });
    // How often the load was polled a second time, its first poll over.
    let polled_again: Arc<AtomicU32> = Arc::default();
    let host = {
        let polled_again: Arc<AtomicU32> = polled_again.clone();
        node!(|x, z, held_up| (a: u32, b: u32) {
            let v: u32 = *x.get() * 10_000 + *z.get() * 1_000 + *held_up.get();
            let (held, polled_again): (Hold, Arc<AtomicU32>) = (hold_load.clone(), polled_again.clone());
            emit { b: v };
            if v == 21_010 {
                emit { a: async move {
                    held.hold();
                    tokio::task::yield_now().await;
                    polled_again.fetch_add(1, Ordering::SeqCst);
                    v
                } };
            } else {
                emit { a: v };
            }
        })
    };
    let seen: (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _sees_a: DerivedHandle<()> = {
        let seen: Arc<AtomicU32> = seen.0.clone();
        node!(|host.a| seen.store(*host.a.get(), Ordering::SeqCst))
    };
    let _sees_b: DerivedHandle<()> = {
        let seen: Arc<AtomicU32> = seen.1.clone();
        node!(|host.b| seen.store(*host.b.get(), Ordering::SeqCst))
    };
    lithia::testing::settled(&x).await;

    delivers_x_during_a_first_poll((&x, &z), (&load, &writer, &memo)).await;
    load.open();
    // The first poll has ended, the node's entry for the window still waiting for `held_up`.
    until(|| polled_again.load(Ordering::SeqCst) == 1).await;
    memo.open();
    lithia::testing::settled(&x).await;
    assert_eq!((seen.0.load(Ordering::SeqCst), seen.1.load(Ordering::SeqCst)), (21_020, 21_020));
}
