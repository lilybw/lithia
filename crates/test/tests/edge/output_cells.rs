// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Output cells at their edges: values equal to what they hold, what ends with their host-node, and misuse (spec §3.7).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::until;

use super::drops::Flags;

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

/// An async body's emit of the value its output holds changes nothing: no reader runs, no stream wakes.
#[lithia::test]
async fn an_emit_equal_to_the_output_changes_nothing() {
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let emitted: Arc<AtomicU32> = Arc::default();
    let done: Arc<AtomicU32> = emitted.clone();
    let fed = node!((last: u32) async move {
        while let Some(v) = rx.recv().await {
            emit { last: v };
            tokio::task::yield_now().await; // the poll ends, and the emit commits
            done.fetch_add(1, Ordering::SeqCst);
        }
    });
    let runs: Arc<AtomicU32> = Arc::default();
    let counted: Arc<AtomicU32> = runs.clone();
    let reader: DerivedHandle<u32> = node!(|fed.last| {
        counted.fetch_add(1, Ordering::SeqCst);
        *fed.last.get()
    });
    lithia::testing::settled(&reader).await;
    tx.send(5).unwrap();
    until(|| count(&emitted) == 1).await;
    lithia::testing::settled(&reader).await;
    assert_eq!(*reader.get(), 5);
    let before: u32 = count(&runs);
    tx.send(5).unwrap(); // equal: nothing changes
    until(|| count(&emitted) == 2).await;
    lithia::testing::settled(&reader).await;
    assert_eq!(count(&runs), before, "the reader ran on an emit that changed nothing");
    tx.send(6).unwrap();
    until(|| count(&emitted) == 3).await;
    lithia::testing::settled(&reader).await;
    assert_eq!((*reader.get(), count(&runs)), (6, before + 1));
}

/// A write of the value an output holds changes nothing either.
#[lithia::test]
async fn a_write_equal_to_the_output_changes_nothing() {
    let host = node!((x: u32) {});
    let runs: Arc<AtomicU32> = Arc::default();
    let counted: Arc<AtomicU32> = runs.clone();
    let reader: DerivedHandle<u32> = node!(|host.x| {
        counted.fetch_add(1, Ordering::SeqCst);
        *host.x.get()
    });
    host.x.set(7); // the first write lands whatever it holds
    lithia::testing::settled(&reader).await;
    let before: u32 = count(&runs);
    host.x.set(7);
    lithia::testing::settled(&reader).await;
    assert_eq!(count(&runs), before, "the reader ran on a write that changed nothing");
    host.x.set(8);
    lithia::testing::settled(&reader).await;
    assert_eq!((*reader.get(), count(&runs)), (8, before + 1));
}

/// An output outlives its host-node: its streams go on, and its value stays, until it is disposed of itself.
#[lithia::test]
async fn an_outputs_streams_and_value_outlive_its_host_node() {
    let dropped: Arc<AtomicBool> = Arc::default();
    let host = node!((x { init: Flags(dropped.clone()) }, y: u32) {});
    let mut stream: lithia::Changes<u32> = host.y.changes();
    assert_eq!(stream.next().await.as_deref(), Some(&0));
    lithia::dispose(&host);
    host.y.set(1);
    let changed: Result<Option<lithia::Ref<u32>>, tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
    assert_eq!(changed.ok().flatten().as_deref(), Some(&1), "the output's stream ended with its host-node");
    assert!(!dropped.load(Ordering::SeqCst), "the output's value dropped with its host-node");
    lithia::dispose(&host.x);
    let _ = lithia::testing::live_nodes().await;
    assert!(dropped.load(Ordering::SeqCst), "the output's value outlived its disposal");
}

/// An emit carried out of a creation run is refused once that has ended, also on the thread that ran it (spec §3.6).
#[lithia::test]
async fn emit_outside_a_body_panics_after_a_body_ran_on_the_thread() {
    let mut carried: Option<Box<dyn Fn()>> = None;
    let host = node!((x: u32) {
        emit { x: 1 };
        carried = Some(Box::new(move || emit { x: 3 }));
    });
    let emit_late: Box<dyn Fn()> = carried.expect("the body ran");
    let outside: Result<(), Box<dyn std::any::Any + Send>> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(emit_late));
    assert!(outside.is_err(), "an emit outside every body was collected by a body that had ended");
    assert_eq!(*host.x.get(), 1);
}

/// Emits of an output past the sixty-fourth are all kept: the last of a body's emits is the one that lands.
#[lithia::test]
async fn the_last_emit_of_an_output_past_the_sixty_fourth_lands() {
    let n: SourceHandle<u32> = node!(0);
    let wide = node!(|n| (o0: u32, o1: u32, o2: u32, o3: u32, o4: u32, o5: u32, o6: u32, o7: u32, o8: u32, o9: u32, o10: u32, o11: u32, o12: u32, o13: u32, o14: u32, o15: u32, o16: u32, o17: u32, o18: u32, o19: u32, o20: u32, o21: u32, o22: u32, o23: u32, o24: u32, o25: u32, o26: u32, o27: u32, o28: u32, o29: u32, o30: u32, o31: u32, o32: u32, o33: u32, o34: u32, o35: u32, o36: u32, o37: u32, o38: u32, o39: u32, o40: u32, o41: u32, o42: u32, o43: u32, o44: u32, o45: u32, o46: u32, o47: u32, o48: u32, o49: u32, o50: u32, o51: u32, o52: u32, o53: u32, o54: u32, o55: u32, o56: u32, o57: u32, o58: u32, o59: u32, o60: u32, o61: u32, o62: u32, o63: u32, o64: u32) {
        let _ = n.get();
        emit { o64: 5 };
        emit { o64: 0 }; // equal to what the output held before the body
    });
    lithia::flush().await; // the creation run's emits are the outputs' first values
    n.set(1);
    lithia::flush().await;
    assert_eq!(*wide.o64.get(), 0, "the first emit landed, and the second was taken for an unchanged one");
}

/// Panics when dropped if it says so.
#[derive(Default)]
struct PanicsOnDrop(bool);

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        if self.0 {
            panic!("output-drop-probe-4417");
        }
    }
}

/// A value an emit displaces drops off the protocol: a panic in its drop is reported and harms no run.
#[lithia::test]
async fn a_displaced_emit_whose_drop_panics_is_reported_not_raised() {
    let _ = lithia_test::events();
    let n: SourceHandle<u32> = node!(0);
    let host = node!(|n| (out { equals: |_: &PanicsOnDrop, _: &PanicsOnDrop| false }) {
        emit { out: PanicsOnDrop(*n.get() == 0) };
    });
    lithia::flush().await;
    n.set(1); // the run's emit displaces the one that panics when dropped
    let flushed: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(5), lithia::flush()).await;
    assert!(flushed.is_ok());
    let reported: Option<lithia_test::Captured> = lithia_test::find(
        tracing::Level::WARN,
        &["a dropped value panicked", "output-drop-probe-4417"],
        Duration::from_secs(5),
    )
    .await;
    assert!(reported.is_some(), "the panic is reported where the value drops");
    assert!(host.out.node.state().get() == lithia::State::Ready);
    assert!(!host.out.get().0);
}
