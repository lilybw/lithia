// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A leaf its `let` names takes its name in its module, as a sub-graph does: an alias the module declares of
// that name, as code that named a leaf's type itself did, is an error at `types!()` and at the `node!`, never
// a type hidden (spec §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

#[allow(dead_code)]
type Count = SourceHandle<u32>;

fn main() {
    let count: Count = node!(0u32);
    let _ = count;
}
