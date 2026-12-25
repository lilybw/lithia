// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Records the compiler, and lithia's and tokio's versions in the lock file of the workspace being
//! built, for the results' metadata.

#[path = "build/recorded.rs"]
mod recorded;

fn main() {
    recorded::record("LITHIA_BENCH", &["lithia-core", "tokio"]);
}
