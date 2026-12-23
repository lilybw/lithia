// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _a: DerivedHandle<u32> = node!(|n| *n.get(), { resilience: WHOLE });
    let _b: DerivedHandle<u32> = node!(|n| *n.get(), { batches: lithia::resilience::NONE });
}
