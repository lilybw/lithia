// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// tokio's attribute as lithia's takes it: through a re-export, with arguments lithia never names, pausing
// the clock, and none at all, under `#![deny(warnings)]` (spec §3.5).
#![deny(warnings)]

mod rt {
    pub use tokio::main;
}

#[lithia::test(tokio::test(start_paused = true))]
async fn paused() {}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn threads() {}

#[lithia::test]
async fn bare() {}

#[lithia::main(rt::main(flavor = "current_thread", name = "entry"))]
async fn main() {
    assert_eq!(tokio::runtime::Handle::current().name(), Some("entry"));
    let n: lithia::SourceHandle<u32> = lithia::node!(1);
    lithia::flush().await;
    assert_eq!(*n.get(), 1);
}
