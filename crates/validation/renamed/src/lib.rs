// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CM (spec §13): lithia-core depended on as `reactive`, and no crate named `lithia`. Every form below expands
//! to paths through `::reactive`, and its calls are sites, named by their `let`s, under that name too (spec §4.3).

use reactive::{DerivedHandle, SourceHandle, node};

reactive::types!(Dto: #[derive(Clone, Copy, Debug, PartialEq)]);

/// A named sub-graph called by the renamed path, with a nested one called bare.
pub fn make(start: u32) -> Pos {
    let pos: Pos = reactive::node!(
        pub x: u32 = start,
        pub doubled: u32 = |x| *x.get() * 2,
        pub size: node!(pub w: u32 = 3),
    );
    pos
}

/// A named leaf.
pub fn count(start: u16) -> Count {
    let count: Count = ::reactive::node!(start as u32);
    count
}

/// An unnamed sub-graph whose name is read from its `let`: `RectRect`.
pub fn rect() -> (&'static str, &'static str) {
    let rect = node!(w: 2u32, h: 3u32);
    (rect.node.site().name, rect.node.site().path)
}

/// A derived node with outputs, a keyed node and an async one, each of whose expansions names lithia's paths.
pub fn forms(input: &SourceHandle<u32>) -> (DerivedHandle<u32>, DerivedHandle<u64>, DerivedHandle<u32>) {
    let input: SourceHandle<u32> = input.clone();
    let split = node!(|input| (low: u32) {
        emit { low: *input.get() % 10 };
    });
    let key: u32 = 7;
    let keyed: DerivedHandle<u64> = node!(|input| u64::from(*input.get()) * 7, { key: key });
    let awaited: DerivedHandle<u32> = node!(async |input| *input.get() + 1, { init: 0 });
    (split.low.clone(), keyed, awaited)
}
