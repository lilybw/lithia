// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `types!()` stands once in a module; a second call defines nothing, and names the first (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(x: u32 = 1);
    pos
}

lithia::types!();

fn main() {
    let _ = make();
}
