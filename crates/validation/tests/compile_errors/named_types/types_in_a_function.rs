// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `types!()` stands among its module's items; inside a function it defines nothing, and says so (spec §4.3, §4.6).
fn main() {
    lithia::types!();
}
