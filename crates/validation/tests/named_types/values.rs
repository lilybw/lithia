// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A named type's values read from its views and written back: `values()` clones each `pub` sub-node's value, a
//! nested and another named type's included, and `set_values()` writes the `pub` source ones in one batch (spec §4.3).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!(Dto: #[derive(Clone, Debug, PartialEq)]);

/// A named type another one holds by name.
pub fn tag(code: u8) -> Tag {
    let tag: Tag = node!(pub code: u8 = code);
    tag
}

/// A sub-graph of every role, a nested sub-graph, another named type and a sub-node that is not `pub`.
pub fn sheet(seen: &SourceHandle<String>) -> Sheet {
    let seen: SourceHandle<String> = seen.clone();
    let tag: Tag = tag(7);
    let sheet: Sheet = node!(
        pub a: u32 = 1,
        pub b: u32 = 2,
        pub sum: u32 = |a, b| *a.get() + *b.get(),
        pub seen: String = seen.accessor(),
        pub size: node!(pub w: u8 = 3),
        pub tag: tag,
        hidden: u32 = 9,
    );
    let _ = sheet.hidden.get();
    sheet
}

/// Types whose values derive nothing.
pub mod plain {
    use lithia::node;

    lithia::types!();

    /// A value that is not `Clone`, whose type's views have no `values()`.
    pub struct Opaque;

    /// A named type whose values are not `Clone`.
    pub fn boxed() -> Boxed {
        let boxed: Boxed = node!(pub opaque: Opaque = Opaque);
        boxed
    }
}

/// A derived node reading `sheet`'s `a` and `b`, and how many times it has run.
pub fn watched(sheet: &Sheet) -> (DerivedHandle<u32>, Arc<AtomicU32>) {
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let counted: Arc<AtomicU32> = runs.clone();
    let both: DerivedHandle<u32> = node!(|sheet.a as a, sheet.b as b| {
        counted.fetch_add(1, Ordering::SeqCst);
        *a.get() * 100 + *b.get()
    });
    (both, runs)
}

/// The id of `sheet`'s sub-node that is not `pub`, which only its module reads.
pub fn hidden_id(sheet: &Sheet) -> lithia::NodeId {
    sheet.hidden.id()
}
