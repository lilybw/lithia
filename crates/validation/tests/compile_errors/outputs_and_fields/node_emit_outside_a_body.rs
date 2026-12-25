// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `emit { node: … }` in a source node's value, which is no body, with an empty output list too (spec §3.6, §4.6).
use lithia::node;

fn main() {
    let _value = node!({
        emit { node: 1 };
        2
    });
    let _empty_list = node!(() { emit { node: 1 } });
    lithia::emit! { node: 1 };
}
