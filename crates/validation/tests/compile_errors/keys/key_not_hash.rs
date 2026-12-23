// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, SourceHandle};

#[lithia::main]
async fn main() {
    let _n: SourceHandle<u32> = node!(1, { key: 0.5f64 });
    let weight: f64 = 0.5;
    let _m: SourceHandle<u32> = node!(1, { key: |weight| *weight });
}
