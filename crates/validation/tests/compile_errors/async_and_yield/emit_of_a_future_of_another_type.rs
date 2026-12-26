// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An output is of its type, never of a future: one emitted gives a value of that type (spec §3.6, §3.7).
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
}
