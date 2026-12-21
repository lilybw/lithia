// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The `node!`s one named `let` may take make one type, so they must agree; where they do not, the later one's
// `node!` names both and the first difference (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn pick(wide: bool) -> Pick {
    let pick: Pick = if wide { node!(pub w: u32 = 10) } else { node!(pub w: u64 = 1) };
    pick
}

fn choose(kind: u8) -> Choice {
    let choice: Choice = match kind {
        0 => node!(pub w: u32 = 0, pub h: u32 = 1),
        _ => node!(pub w: u32 = 0, pub d: u32 = 1),
    };
    choice
}

fn main() {
    let _ = (pick(true), choose(0));
}
