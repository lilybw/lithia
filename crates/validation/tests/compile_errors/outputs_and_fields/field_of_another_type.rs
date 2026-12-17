// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A typed field whose node holds another type than its own (spec §3.7).
use lithia::node;

fn main() {
    let _rect = node!(w: u32 = 2.5, h: 3u32);
}
