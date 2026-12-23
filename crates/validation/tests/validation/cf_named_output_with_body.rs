// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CF: `|x| name { … }` declares an output with a body, and a body returns a struct literal in parentheses
//! (spec §3.1, §3.7).

use lithia::{DerivedHandle, SourceHandle, node};

/// The struct a body of Case CF returns.
#[derive(Clone, Debug, Default, PartialEq)]
struct Point {
    x: u32,
    y: u32,
}

// The refused form, braces only a struct literal can hold, is in `compile_errors/outputs_and_fields`.
#[lithia::test]
async fn case_cf_a_name_and_a_block_declare_an_output() {
    let n: SourceHandle<u32> = node!(1);
    let next = node!(|n| following { emit { following: *n.get() + 1 } });
    let point: DerivedHandle<Point> = node!(|n| (Point { x: *n.get(), y: 0 }));
    lithia::flush().await;
    assert_eq!(*next.following.get(), 2);
    assert_eq!(*point.get(), Point { x: 1, y: 0 });
}
