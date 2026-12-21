// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named type's views and trait take their names in its module too: an item of a view's name, and a site named
// like another's view, collide, each reported at `types!()` and at the `node!` (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

#[allow(dead_code)]
struct RectFields;

fn main() {
    let rect: Rect = node!(w: u32 = 1);
    let pos: Pos = node!(x: u32 = 1);
    let values: PosDto = node!(y: u32 = 2);
    let _ = (rect, pos, values);
}
