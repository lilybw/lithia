// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `key` on a node of fields finds it again with its outputs, so a field that is a node of its own can't be one (spec §4.7).
use lithia::{SourceHandle, node};

fn main() {
    let _derived = node!(w: 2u32, double: |w| *w.get() * 2, { key: 3 });
    let _written = node!(w: 2u32, h: node!(3u32), { key: 3 });
    let _reads = node!(w: 2u32, h: *w.get() + 1, { key: 3 });
    let made: SourceHandle<u32> = node!(3);
    let _by_its_type = node!(w: 2u32, h: made, { key: 3 });
}
