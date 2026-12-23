// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{SourceHandle, node};

fn main() {
    let _a: SourceHandle<u32> = node!(0, { no_equals, equals: lithia::eq });
    let _b: SourceHandle<u32> = node!(0, { no_equals: true });
    let _c: SourceHandle<u32> = node!(0, { equals });
}
