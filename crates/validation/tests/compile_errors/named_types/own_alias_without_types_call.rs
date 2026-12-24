// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Without `types!()` in its module, a function's return type that is the module's own alias or an imported one is
// still an error saying what the name is, with the handle to write in its place; a name nothing declares says to
// add `types!()`, or to write the handle (spec §4.3, §4.6).
use lithia::{DerivedHandle, SourceHandle, node};

mod aliases {
    pub type Shared = lithia::DerivedHandle<u64>;
}

use aliases::Shared;

type Counter = DerivedHandle<u64>;

fn counter(n: &SourceHandle<u64>) -> Counter {
    node!(|n| -> u64 { *n.get() * 2 })
}

fn shared(n: &SourceHandle<u64>) -> Shared {
    node!(|n| -> u64 { *n.get() + 1 })
}

fn count() -> Count {
    node!(0u32)
}

fn main() {
    let n: SourceHandle<u64> = node!(1u64);
    let _ = (counter(&n), shared(&n), count());
}
