// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `key` on a node of fields, whatever its fields are, and on a node whose value loads (spec §4.7).
use lithia::{SourceHandle, node};

async fn fetch(id: u32) -> u32 {
    id
}

#[tokio::main]
async fn main() {
    let _derived = node!(w: 2u32, double: |w| *w.get() * 2, { key: 3 });
    let _written = node!(w: 2u32, h: node!(3u32), { key: 3 });
    let _reads = node!(w: 2u32, h: *w.get() + 1, { key: 3 });
    let made: SourceHandle<u32> = node!(3);
    let _given = node!(w: 2u32, h: made, { key: 3 });
    let _own = node!(w: 2u32 { key: "w" }, h: 3u32, { key: 3 });
    let _loads = node!(fetch(7), { key: 7 });
    let _loads_with_init = node!(fetch(7), { key: 7, init: 0 });
}
