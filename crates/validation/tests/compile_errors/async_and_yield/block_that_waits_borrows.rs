// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A block whose emit in the middle waits goes on in the node's task, so it owns what it uses (spec §3.1, §3.6).
use lithia::{SourceHandle, node};

async fn load(id: u32) -> u32 {
    id
}

fn borrows(id: u32, name: &str) {
    let _last_act: SourceHandle<u32> = node!({ emit { node: load(id) } });
    let _at_once: SourceHandle<usize> = node!({
        emit { node: 0 };
        emit { node: name.len() };
    });
    let _waits: SourceHandle<u32> = node!({
        emit { node: load(1) };
        emit { node: id };
    });
}

fn main() {
    borrows(1, "a");
}
