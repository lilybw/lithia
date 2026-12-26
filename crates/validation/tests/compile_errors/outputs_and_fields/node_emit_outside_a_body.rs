// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `emit { node: … }` in a source node's value that is no block, so no body, or is in parentheses (spec §3.6, §4.6).
use lithia::node;

fn main() {
    let _value = node!(if true { emit { node: 1 } });
    let _as_it_is = node!(({ emit { node: 1 } }));
    lithia::emit! { node: 1 };
}
