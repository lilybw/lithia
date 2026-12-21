// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Sites of a file `lib.rs` includes into its module `included`: they take their names from this file, and the
// module's `types!()` defines the named ones.

/// A named sub-graph of an included file.
pub fn shown() -> Shown {
    let shown: Shown = lithia::node!(pub a: u32 = 1, pub inner: lithia::node!(pub b: u8 = 2));
    shown
}

/// An unnamed sub-graph of an included file: its name and node path.
pub fn unnamed() -> (&'static str, &'static str) {
    let made = lithia::node!(a: 1u32, b: 2u32);
    (made.node.site().name, made.node.site().path)
}
