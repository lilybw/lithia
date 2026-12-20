// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// tokio's attribute pauses the clock, which needs lithia's `test-util` feature (spec §4.6).

#[lithia::main(tokio::main(flavor = "current_thread", start_paused = true))]
async fn main() {}
