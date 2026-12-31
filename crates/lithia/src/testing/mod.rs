// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What tests wait on and count, with lithia's `test-util` feature ([spec §11.3]); unstable, may change in any release.
//! `lithia::testing::settled(&user).await;`
//!
//! [spec §11.3]: https://lilybw.com/lithia/spec/#113-scopes

pub(crate) mod cut_reruns;
pub(crate) mod progress;
pub(crate) mod run_tasks;
#[cfg(feature = "test-util")]
mod settled;
pub(crate) mod trace;

#[cfg(feature = "test-util")]
pub use settled::{live_nodes, settled};

#[cfg(lithia_loom)]
std::thread_local! {
    /// Of the model that runs on this thread, all of whose threads do.
    static LAST_EMISSIONS_HAVE_NO_TIME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// From here on in this test, a node that is to be culled has no time at all for its last emission.
#[cfg(lithia_loom)]
pub fn no_time_for_last_emissions() {
    LAST_EMISSIONS_HAVE_NO_TIME.set(true);
}

#[cfg(lithia_loom)]
pub(crate) fn last_emissions_have_no_time() -> bool {
    LAST_EMISSIONS_HAVE_NO_TIME.get()
}
