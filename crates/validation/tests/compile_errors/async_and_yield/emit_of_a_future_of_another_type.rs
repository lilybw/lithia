// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A future gives a node its value where it gives one of the node's type, emitted or returned (spec §3.6, §4.6).
use lithia::{SourceHandle, node};

async fn name() -> String {
    String::new()
}

fn main() {
    let _typed = node!((n: i32) { emit { n: name() }; });
    let _inferred: SourceHandle<i32> = node!({
        emit { node: 1 };
        emit { node: name() };
    });
    let _returned = node!(|_typed.n| -> i32 { name() });
}
