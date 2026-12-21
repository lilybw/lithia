// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A sub-node's visibility is its field's, so a restriction must name a module the `node!` is in (spec §3.7).
use lithia::node;

mod shapes {}

fn main() {
    let rect = node!(pub(in crate::shapes) w: 2u32, pub(super) h: 3u32);
    let _ = (&rect.w, &rect.h);
}
