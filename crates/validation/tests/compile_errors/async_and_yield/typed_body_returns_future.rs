// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

async fn fetch(id: u32) -> u32 {
    id
}

fn main() {
    let id: SourceHandle<u32> = node!(1);
    // A written type is the body's value: a future of it is awaited where it is written.
    let _user: DerivedHandle<u32> = node!(|id|: u32 { fetch(*id.get()) });
}
