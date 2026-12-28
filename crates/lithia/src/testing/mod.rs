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
