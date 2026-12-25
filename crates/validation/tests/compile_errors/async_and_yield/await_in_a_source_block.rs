// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A source node's block that emits runs as the node is made, so it cannot await (spec §3.1, §4.6).
use lithia::{SourceHandle, node};

async fn load() -> u32 {
    7
}

async fn awaiting() {
    let _alone: SourceHandle<u32> = node!({
        let loaded: u32 = load().await;
        emit { node: loaded }
    });
    let _host = node!((low: u32) { emit { low: load().await } });
    let _awaits: SourceHandle<u32> = node!(async { emit { node: load().await } });
}

fn main() {
    drop(awaiting());
}
