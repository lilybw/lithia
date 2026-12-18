// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A `node!` a `macro_rules!` body writes stands where the file has no call, so `types!()` cannot define the type
// its `let` names there; its `node!` says so and to name it where the macro is called (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

macro_rules! make_pos {
    ($v:expr) => {{
        let pos: Written = node!(pub x: u32 = $v);
        pos
    }};
}

fn main() {
    let _ = make_pos!(1);
}
