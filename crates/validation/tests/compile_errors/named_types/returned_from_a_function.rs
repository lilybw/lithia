// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The values one function returns make the one type its return type names, as the `node!`s of one named `let`
// do; a `let` of that name in it names another site, which takes the name first; and a leaf it returns says its
// value's type, or is told to write its handle as the return type (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

fn make() -> u32 {
    3
}

fn pick(wide: bool) -> Pick {
    if wide {
        return node!(pub w: u32 = 10);
    }
    node!(pub w: u64 = 1)
}

fn both(early: bool) -> Both {
    let both: Both = node!(pub w: u32 = 1);
    if early {
        return both;
    }
    node!(pub w: u32 = 2)
}

fn count() -> Count {
    node!(make())
}

fn main() {
    let _ = (pick(true), both(true), count());
}
