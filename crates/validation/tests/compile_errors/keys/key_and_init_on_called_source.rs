// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `init` with `key` on a source node that calls a function: it starts with the value (spec §4.6).
use lithia::node;

fn make() -> u32 {
    5
}

fn main() {
    let _ = node!(make(), { key: 1u32, init: 0 });
}
