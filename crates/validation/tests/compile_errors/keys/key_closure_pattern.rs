// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, SourceHandle};

#[lithia::main]
async fn main() {
    let pair: (u32, u32) = (1, 2);
    let _n: SourceHandle<u32> = node!(1, { key: |(a, _b)| *a });
    let _ = pair;
}
