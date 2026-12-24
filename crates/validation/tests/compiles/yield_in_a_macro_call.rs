// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A `yield` inside a macro call in a body is the macro's, as in `async_stream::stream! { yield x; }`: node! leaves
//! it to the macro (spec §4.6).
#![deny(warnings)]

use lithia::{DerivedHandle, SourceHandle, node};

/// Takes `yield` as tokens and makes something else of them: the sum of what it yields.
macro_rules! sum_yields {
    ($(yield $value:expr;)*) => {
        0u32 $(+ $value)*
    };
}

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(1);
    let summed: DerivedHandle<u32> = node!(|n| *n.get() + sum_yields!(yield 2; yield 3;));
    lithia::flush().await;
    assert_eq!(*summed.get(), 6);
}
