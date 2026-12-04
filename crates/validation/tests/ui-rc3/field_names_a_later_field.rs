// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field sees only the fields before it (spec §4.6).
use lithia::node;

fn main() {
    let _r = node!(area: node!(|w| *w.get() * 2), w: 2u32);
}
