// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named type's fields take the visibility written at the site, private where none is: another module reads
// only the `pub` ones, its nested sub-graphs' included, and the type's trait has a getter of only those
// (spec §3.7, §4.3).
mod shapes {
    use lithia::node;

    lithia::types!();

    pub fn make() -> Pos {
        let pos: Pos = node!(pub x: u32 = 1, y: u32 = 2, pub size: node!(pub w: u32 = 3, h: u32 = 4));
        let _ = (pos.y.get(), pos.size.h.get());
        pos
    }
}

fn main() {
    let pos: shapes::Pos = shapes::make();
    let _ = (pos.x.get(), pos.size.w.get());
    let _ = pos.y.get();
    let _ = pos.size.h.get();
    let _ = (<shapes::Pos as shapes::PosFields>::x(&pos), <shapes::Pos as shapes::PosFields>::y(&pos));
}
