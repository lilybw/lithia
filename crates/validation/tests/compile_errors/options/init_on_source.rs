// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::node;

fn main() {
    let _ = node!(0, { init: 1 });
    let _ = node!((1, 2), { init: (0, 0) }); // a tuple is as ready as a literal
}
