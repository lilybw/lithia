// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `start_paused` on the multi-thread flavour, where tokio cannot pause time (spec §3.5, §4.6).
#[lithia::test(start_paused = true)]
async fn paused() {}

fn main() {
    let _ = paused;
}
