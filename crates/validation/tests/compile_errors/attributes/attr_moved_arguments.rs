// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The runtime's arguments written as lithia's own: each attribute spells them inside tokio's, and the
// function still runs under tokio's own attribute (spec §3.5, §4.6).
#[lithia::test(flavor = "current_thread", start_paused = true)]
async fn paused() {}

#[lithia::test(flavor = "multi_thread", worker_threads = 2)]
async fn threads() {}

#[lithia::test(start_paused)]
async fn bare() {}

#[lithia::main(worker_threads = 1)]
async fn main() {}
