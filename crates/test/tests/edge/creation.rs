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

/// A node a body frees before its first run is its creator's to account for, not the freed node's.
#[lithia::test]
async fn a_node_freed_inside_a_body_before_its_first_run_is_not_warned_about() {
    let _ = events();
    let trigger: SourceHandle<u32> = node!(0);
    let line: u32 = line!() + 3;
    let _maker: DerivedHandle<()> = node!(|trigger| {
        let _ = trigger.get();
        let _: DerivedHandle<u32> = node!(|trigger| *trigger.get());
    });
    lithia::flush().await;
    let at: String = format!("creation.rs:{line}:");
    assert!(!reported(Level::WARN, &["freed before its first run", &at]), "a node made in a body was warned about");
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
                std::future::pending::<()>().await;
                yield 1u32;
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
