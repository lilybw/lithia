// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! One named `let` over several `node!`s, the branches of an `if` or the arms of a `match`: each builds the one
//! type the `let` names, with one name and node path.

use lithia::node;

lithia::types!();

/// One of two sub-graphs of one shape, by an `if`.
pub fn pick(wide: bool) -> Pick {
    let pick: Pick = if wide { node!(pub w: u32 = 10) } else { node!(pub w: u32 = 1) };
    pick
}

/// One of three sub-graphs of one shape, by a `match`, one in a block of its own.
pub fn choose(kind: u8) -> Choice {
    let choice: Choice = match kind {
        0 => node!(pub w: u32 = 2, pub h: u32 = |w| *w.get() + 1),
        1 => {
            let start: u32 = 5;
            node!(pub w: u32 = start, pub h: u32 = |w| *w.get() + 1)
        }
        _ => node!(pub w: u32 = 9, pub h: u32 = |w| *w.get() + 1),
    };
    choice
}

/// One of two leaves of one type.
pub fn level(high: bool) -> Level {
    let level: Level = if high { node!(9u8) } else { node!(1u8) };
    level
}
