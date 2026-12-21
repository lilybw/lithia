// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The visibility `types!(…)` is given is its types': one private to its module is not seen outside it, nested
// types' and leaves' included, and one seen across the crate is not re-exported beyond it (spec §4.3).
mod hidden {
    use lithia::node;

    lithia::types!(pub(self));

    pub(crate) fn make() {
        let _pos: Pos = node!(pub x: u32 = 1, pub size: node!(pub w: u8 = 2));
        let _count: Count = node!(1u8);
    }
}

mod open {
    use lithia::node;

    lithia::types!(pub(crate));

    pub(crate) fn make() {
        let _open: Open = node!(pub y: u32 = 1);
    }
}

pub use open::Open as Visible;

fn main() {
    hidden::make();
    open::make();
    let _: Option<hidden::Pos> = None;
    let _: Option<hidden::pos::Size> = None;
    let _: Option<hidden::Count> = None;
}
