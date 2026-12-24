// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A body whose emits, value and node say no type for the node's own value (spec §3.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _b = node!(|n| {
        if n.get() > 3 {
            emit { node: Default::default() };
        }
    });
}

/// Nor does a body that returns `()`, which only its value's type says.
fn beside_a_returned_unit(n: &SourceHandle<u32>) {
    let _b = node!(|n| {
        emit { node: Default::default() };
        log(*n.get())
    });
}

fn log(_: u32) {}
