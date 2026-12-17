// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::node;

fn answer() -> u32 {
    42
}

fn main() {
    let _ = node!(answer, { init: 1 });
}
