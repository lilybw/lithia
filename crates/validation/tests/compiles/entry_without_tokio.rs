// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A crate whose `tokio` is a module of its own, as it is nothing in a crate that does not depend on tokio:
// the bare attribute reaches tokio through lithia (spec §3.5).
#![deny(warnings)]

mod tokio {}

#[lithia::main]
async fn main() {
    let n: lithia::SourceHandle<u32> = lithia::node!(1);
    lithia::flush().await;
    assert_eq!(*n.get(), 1);
}
