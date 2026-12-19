// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Another crate's named types: `lithia_validation`'s library names them, and this crate writes them, their views
//! and their nested types in its signatures, reads `Generated` of them, and depends on them.

use lithia::{Accessor, DerivedNode, Generated, Setter, SourceNode, node};
use lithia_validation::{Count, Plot, Till};

/// `Generated`'s name and route of a type, through a bound.
fn named<G: Generated>(_: &G) -> (&'static str, &'static str) {
    (G::NAME, G::URL)
}

/// Reads through the type's view, its nested view included.
fn read(view: &Plot<Accessor>) -> u32 {
    *view.x.get() + *view.size.w.get()
}

/// Writes through the nested type's setter view.
fn write(set: &Plot<Setter>) {
    set.size.w.set(10);
}

/// The nested type, by its path in the other crate.
fn size_of(size: &lithia_validation::plot::Size<Accessor>) -> u32 {
    *size.h.get()
}

/// A named leaf's view.
fn counted(count: &Count<Accessor>) -> u32 {
    *count.get()
}

#[lithia::test]
async fn another_crate_writes_named_types_their_views_and_nested_types() {
    let plot: Plot = lithia_validation::plot(1);
    let n: SourceNode<u32> = node!(3);
    let till: Till = lithia_validation::till(&n);
    let count: Count = lithia_validation::count(7);
    lithia::flush().await;
    assert_eq!((read(&plot.accessor()), counted(&count.accessor())), (4, 7));
    write(&plot.setter());
    let area: DerivedNode<u32> = lithia_validation::area(&plot);
    lithia::flush().await;
    assert_eq!((size_of(&plot.accessor().size), *area.get(), lithia_validation::hidden(&plot)), (11, 110, 1));
    let depends: DerivedNode<u64> = node!(|till| *till.get() + 1);
    lithia::flush().await;
    assert_eq!((*depends.get(), *till.coins.get()), (301, 3));
    assert_eq!(named(&plot), ("Plot", "lithia_validation/plot/plot"));
    assert_eq!(named(&plot.size), ("plot::Size", "lithia_validation/plot/plot/size"));
    assert_eq!(named(&plot.accessor()), named(&plot));
    assert_eq!(plot.subtles(), ["x", "y", "hidden", "size"]);
}
