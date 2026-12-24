// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A handle's type written at a field is its node's: a node of another handle is rustc's mismatch at the
// field's value, the written type "expected due to this" (spec §4.3, §4.6).
use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let pos: Pos = node!(x: DerivedHandle<u32> = n);
    let _ = pos;
}
