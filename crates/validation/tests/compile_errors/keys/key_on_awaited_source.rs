// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::node;

async fn fetch(id: u32) -> u32 {
    id
}

fn main() {
    let _ = node!(fetch(7), { key: 7 });
}
