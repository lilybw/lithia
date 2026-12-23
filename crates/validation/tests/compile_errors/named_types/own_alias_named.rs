// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// lithia defines the types of nodes itself: a function's return type that is the module's own alias, or a name it
// imports, names the `node!` it returns as a `let` would, and each is an error at `types!()` and at the `node!`
// saying what the name is and how to mend it (spec §4.3, §4.6).
use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

mod shapes {
    pub struct Spot;
}

#[allow(unused_imports)]
use shapes::Spot;

type Counter = DerivedHandle<u64>;

fn counter(n: &SourceHandle<u64>) -> Counter {
    node!(|n| -> u64 { *n.get() * 2 })
}

fn spot() -> Spot {
    node!(pub w: u32 = 1)
}

fn main() {
    let n: SourceHandle<u64> = node!(1u64);
    let _ = (counter(&n), spot());
}
