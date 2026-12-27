// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `key` on a node of fields, which has no body whose captures would decide a refresh (spec §4.7).
use lithia::node;

fn main() {
    let _fields = node!(w: 2u32, h: 3u32, { key: 3 });
}
