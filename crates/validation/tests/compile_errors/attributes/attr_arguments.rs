// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The attributes' arguments: a flavor they do not know, a `start_paused` that is not a bool, worker
// threads on the current-thread flavor, and an argument without a value (spec §3.5, §4.6).
#[lithia::test(flavor = "single")]
async fn flavor() {}

#[lithia::test(flavor = "current_thread", start_paused = 1)]
async fn paused() {}

#[lithia::test(flavor = "current_thread", worker_threads = 2)]
async fn threads() {}

#[lithia::test(paused)]
async fn bare() {}

fn main() {
    let _ = (flavor, paused, threads, bare);
}
