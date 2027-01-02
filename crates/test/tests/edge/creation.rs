// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What creating a node reports and keeps (spec §4.3, §7.4).

use lithia::{DerivedHandle, SourceHandle, node};
use lithia_test::{events, reported};
use tracing::Level;

fn key_note(line: u32) -> bool {
    reported(Level::DEBUG, &["has no effect outside a body", &format!("creation.rs:{line}:")])
}

/// A key is noted as without effect only on a keyed node made outside every body.
#[lithia::test]
async fn only_a_key_outside_a_body_is_noted() {
    let _ = events();
    let line: u32 = line!() + 1;
    let plain: SourceHandle<u32> = node!(1);
    assert!(!key_note(line), "a node without a key was noted as keyed");
    let line: u32 = line!() + 1;
    let keyed: SourceHandle<u32> = node!(1, { key: 0u8 });
    assert!(key_note(line), "a keyed node outside a body was not noted");
    let (inner, seen): (u32, std::sync::Arc<std::sync::atomic::AtomicU32>) = (line!() + 5, Default::default());
    let marked: std::sync::Arc<std::sync::atomic::AtomicU32> = seen.clone();
    let trigger: SourceHandle<u32> = node!(0);
    let _maker: DerivedHandle<()> = node!(|trigger| {
        let _ = trigger.get();
        let _: SourceHandle<u32> = node!(2, { key: 0u8 });
        marked.store(1, std::sync::atomic::Ordering::SeqCst);
    });
    lithia::flush().await;
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!key_note(inner), "a keyed node made in a body was noted");
    drop((plain, keyed));
}

/// A keyed async node its creator makes again stops the block the last run started.
#[lithia::test]
async fn a_refreshed_async_node_stops_its_old_block() {
    type Stopped = std::sync::Arc<std::sync::Mutex<Vec<u32>>>;
    /// Notes the run it came from when dropped.
    struct Stops(Stopped, u32);
    impl Drop for Stops {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(self.1);
        }
    }
    let stopped: Stopped = Stopped::default();
    let made: std::sync::Arc<std::sync::atomic::AtomicU32> = Default::default();
    let trigger: SourceHandle<u32> = node!(0);
    let noted: Stopped = stopped.clone();
    let _maker: DerivedHandle<Option<SourceHandle<u32>>> = node!(|trigger| {
        let _ = trigger.get();
        let run: u32 = made.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let held: Stops = Stops(noted.clone(), run);
        Some(node!(
            async move {
                let _held: Stops = held;
                std::future::pending::<u32>().await
            },
            { key: 0u8 },
        ))
    });
    lithia::flush().await;
    trigger.set(1); // the keyed node is made again: its block is replaced
    lithia::flush().await;
    let stopped_in_time: Result<(), tokio::time::error::Elapsed> = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        lithia_test::until(|| stopped.lock().unwrap().contains(&0)),
    )
    .await;
    assert!(stopped_in_time.is_ok(), "the block the first run started kept running: {:?}", stopped.lock().unwrap());
}

/// Writes to the source it holds as its thread ends.
struct WritesAtThreadEnd(std::cell::RefCell<Option<SourceHandle<u32>>>);

impl Drop for WritesAtThreadEnd {
    fn drop(&mut self) {
        self.0.take().unwrap().set(5);
    }
}

thread_local! {
    static WRITER: WritesAtThreadEnd = const { WritesAtThreadEnd(std::cell::RefCell::new(None)) };
}

/// A write that stops a block lets what the block made run on, also from a thread whose own state of lithia is gone
/// (spec §7.2, Creator order).
#[lithia::test]
async fn a_node_whose_maker_a_thread_writes_to_as_it_ends_goes_on() {
    let tick: SourceHandle<u32> = node!(1);
    let made: std::sync::Arc<std::sync::Mutex<Option<DerivedHandle<u32>>>> = Default::default();
    let maker: SourceHandle<u32> = {
        let (tick, made) = (tick.clone(), made.clone());
        node!(async move {
            let child: DerivedHandle<u32> = node!(|tick| *tick.get() * 10);
            *made.lock().unwrap() = Some(child);
            std::future::pending::<u32>().await
        })
    };
    lithia_test::until(|| made.lock().unwrap().is_some()).await;
    let child: DerivedHandle<u32> = made.lock().unwrap().take().unwrap();
    let written: SourceHandle<u32> = maker.clone();
    let ending = std::thread::spawn(move || {
        // Before the thread's first use of lithia, so that it goes after what lithia keeps there.
        WRITER.with(|writer: &WritesAtThreadEnd| *writer.0.borrow_mut() = Some(written));
        drop(node!(0u32));
    });
    ending.join().unwrap();
    lithia_test::until(|| *maker.node.state().get() == lithia::State::Ready).await;
    tick.set(7);
    lithia_test::until(|| *child.get() == 70).await;
    assert_eq!(*maker.get(), 5);
}
