// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `emit { … }` outside any `node!`: rustc finds no struct named `emit` (spec §4.6).
fn main() {
    emit { a: 1 };
}
