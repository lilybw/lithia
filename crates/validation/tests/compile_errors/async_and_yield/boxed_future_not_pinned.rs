// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A boxed future is no future until it is pinned, so an emit takes it for a value (spec §3.6).
use std::future::Future;

use lithia::{SourceHandle, node};

async fn load() -> u32 {
    1
}

fn main() {
    let boxed: Box<dyn Future<Output = u32> + Send> = Box::new(load());
    let _loaded: SourceHandle<u32> = node!({ emit { node: boxed } });
}
