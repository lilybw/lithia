// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `types!(…)` takes its types' visibility first, as written for its module: its structs, traits, nested types'
//! modules and their re-exports take it, so a library's types need not be its public API (spec §4.3).
#![deny(warnings, missing_docs)]

use lithia::node;

/// Types seen across the crate and no further.
mod shapes {
    use lithia::node;

    lithia::types!(pub(crate), Dto: #[derive(Debug, PartialEq)]);

    /// A named sub-graph with a nested one, and a named leaf.
    pub(crate) fn make() -> (Pos, Level) {
        let pos: Pos = node!(pub x: u32 = 1, pub size: node!(pub w: u8 = 2, pub inner: node!(pub d: u8 = 3)));
        let level: Level = node!(4u8);
        (pos, level)
    }
}

/// A module whose inner module's types its parent sees.
mod outer {
    /// Types seen in `outer` and no further.
    pub(crate) mod inner {
        use lithia::node;

        lithia::types!(pub(super));

        /// A named sub-graph.
        pub(super) fn make() -> Cell {
            let cell: Cell = node!(pub v: u8 = 5);
            cell
        }
    }

    /// The value of a type `inner` gives `outer` alone.
    pub(crate) fn read() -> u8 {
        let cell: inner::Cell = inner::make();
        let fields: &dyn Fn(&inner::Cell) -> u8 = &|cell: &inner::Cell| -> u8 { *inner::CellFields::v(cell).get() };
        fields(&cell)
    }
}

#[lithia::main]
async fn main() {
    let (pos, level): (shapes::Pos, shapes::Level) = shapes::make();
    let size: &shapes::pos::Size = &pos.size;
    let inner: &shapes::pos::size::Inner = &size.inner;
    let accessor: shapes::PosAccessor = pos.accessor();
    let dto: shapes::pos::SizeDto = shapes::pos::SizeDto { w: 2, inner: shapes::pos::size::InnerDto { d: 3 } };
    assert_eq!((*accessor.x.get(), *inner.d.get(), *level.get(), outer::read()), (1, 3, 4, 5));
    assert_eq!(dto, shapes::pos::SizeDto { w: *size.w.get(), inner: shapes::pos::size::InnerDto { d: 3 } });
    let _ = node!(0u8);
}
