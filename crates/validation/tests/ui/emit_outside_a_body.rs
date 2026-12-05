// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `emit` outside a node! body (spec §4.6).
use lithia::node;

fn main() {
    let _b = node!((low { init: 0u32 }) { emit { low: 1 } });
    lithia::emit! { low: 2 };
}
