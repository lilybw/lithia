// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

struct NoDefault(u32);

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _wrapped: DerivedHandle<NoDefault> = node!(|n| NoDefault(*n.get()));
}
