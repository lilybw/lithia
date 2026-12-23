// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, SourceHandle};

fn main() {
    let _line: SourceHandle<u32> = node!(__LITHIA_SITE.line);
}
