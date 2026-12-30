// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Helpers shared by lithia's test crates: one tracing collector per binary, and polling waits.
//! The edge-case tests themselves live in `tests/`.

use std::panic::Location;
use std::time::{Duration, Instant};

pub mod events;

pub use events::{Captured, events, find, reported, warned};

/// Real time a wait may take: less than a test may, so that the wait that hangs is the one named.
const WAIT_LIMIT: Duration = Duration::from_secs(if cfg!(miri) { 1_800 } else { 10 });

/// Waits until `done` holds, polling every millisecond; panics naming its caller's line once ten seconds have passed.
#[track_caller]
pub fn until(mut done: impl FnMut() -> bool) -> impl Future<Output = ()> {
    let caller: &Location<'_> = Location::caller();
    async move {
        let began: Instant = Instant::now();
        while !done() {
            assert!(began.elapsed() < WAIT_LIMIT, "{caller}: what the test waits for didn't come in {WAIT_LIMIT:?}");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
}
