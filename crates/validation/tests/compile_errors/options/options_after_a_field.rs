// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field's options follow its value once, with no comma, and are those its value alone takes; a `node!` holds its own,
// and an input has none (spec §3.2, §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _a = node!(x: node!(5u32) { no_equals }, y: 1u32);
    let _b = node!(x: 5u32 { no_equals } { disposed: MASK }, y: 1u32);
    let _c = node!(x: 5u32 { no_equal }, y: 1u32);
    let _d = node!(x: 5u32 { batches: DISABLED }, y: node!(1u32, { resilience: NONE }));
    let _e = node!(x: |n { disposed: MASK }| *n.get(), y: 1u32);
    let _f = node!(|n { disposed: MASK }| *n.get());
    let _g = node!(x: 5u32 { init: 1 }, y: 1u32);
    let _h = node!(x: n.clone() { no_equals }, y: 1u32);
    let _i = node!(x: 5u32 { resilience: NONE }, y: 1u32);
    let _j = node!(x: (5u32 + 1) { no_equal }, y: 1u32);
}
