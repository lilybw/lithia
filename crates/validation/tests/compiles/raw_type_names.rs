// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A `let` may name its node's type by a raw identifier, a keyword's, which the type then takes raw (spec §4.3).
#![allow(non_camel_case_types)]

use lithia::{SubGraphType, node};

lithia::types!();

fn make() -> r#match {
    let made: r#match = node!(pub x: u32 = 1, pub y: u32 = |x| *x.get() + 1);
    made
}

fn count() -> r#type {
    let count: r#type = node!(5u32);
    count
}

#[lithia::main]
async fn main() {
    let made: r#match = make();
    let read: matchAccessor = made.accessor();
    let count: r#type = count();
    lithia::flush().await;
    assert_eq!((*read.x.get(), *made.y.get(), *count.get()), (1, 2, 5));
    assert_eq!((r#match::NAME, r#match::PATH), ("match", concat!(module_path!(), "::make@made")));
}
