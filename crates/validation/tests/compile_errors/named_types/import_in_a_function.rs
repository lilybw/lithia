// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's type is defined among its module's items, where a `use` inside a function brings nothing
// into scope: `types!()` names the import, its function and the site (spec §4.3, §4.6).
use lithia::node;

lithia::types!();

mod time {
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Seconds(pub u32);
}

fn make() -> Timed {
    use time::Seconds;
    let timed: Timed = node!(pub after: Seconds = Seconds(3));
    timed
}

fn main() {
    let _ = make();
}
