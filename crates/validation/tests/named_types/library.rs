// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Another crate's named types: `lithia_validation`'s library names them, and this crate writes them, their views
//! and their nested types in its signatures, reads `SubGraphType` of them, and depends on them.

use lithia::{DerivedHandle, SourceHandle, SubGraphType, Views, node};
use lithia_validation::{Count, CountAccessor, Plot, PlotAccessor, PlotDto, PlotFields, PlotSetter, Till};

/// `SubGraphType`'s name and node path of a type, through a bound.
fn named<G: SubGraphType>(_: &G) -> (&'static str, &'static str) {
    (G::NAME, G::PATH)
}

/// Reads through the type's view, its nested view included.
fn read(view: &PlotAccessor) -> u32 {
    *view.x.get() + *view.size.w.get()
}

/// Writes through the nested type's setter view.
fn write(set: &PlotSetter) {
    set.size.w.set(10);
}

/// The nested type, by its path in the other crate.
fn size_of(size: &lithia_validation::plot::SizeAccessor) -> u32 {
    *size.h.get()
}

/// A named leaf's view.
fn counted(count: &CountAccessor) -> u32 {
    *count.get()
}

#[lithia::test]
async fn another_crate_writes_named_types_their_views_and_nested_types() {
    let plot: Plot = lithia_validation::plot(1);
    let n: SourceHandle<u32> = node!(3);
    let till: Till = lithia_validation::till(&n);
    let count: Count = lithia_validation::count(7);
    lithia::flush().await;
    assert_eq!((read(&plot.accessor()), counted(&count.accessor())), (4, 7));
    write(&plot.setter());
    let area: DerivedHandle<u32> = lithia_validation::area(&plot);
    lithia::flush().await;
    assert_eq!((size_of(&plot.accessor().size), *area.get(), lithia_validation::hidden(&plot)), (11, 110, 1));
    let depends: DerivedHandle<u64> = node!(|till| *till.node.get() + 1);
    lithia::flush().await;
    assert_eq!((*depends.get(), *till.coins.get()), (301, 3));
    assert_eq!(named(&plot), ("Plot", "lithia_validation::plot@plot"));
    assert_eq!(named(&plot.size), ("plot::Size", "lithia_validation::plot@plot.size"));
    assert_eq!(named(&plot.accessor()), named(&plot));
    assert_eq!(plot.node.subtle_names(), ["x", "y", "hidden", "size"]);
    // The other crate's trait and values: its `pub` sub-nodes, read through any view.
    assert_eq!((*x_of(&plot).get(), *x_of(&plot.accessor()).get()), (1, 1));
    let values: <Plot as Views>::Dto = lithia_validation::values(1);
    assert_eq!((*x_of(&values), values.size.h), (1, 4));
    // Its values hold only its `pub` sub-nodes, so this crate writes them too.
    let written: PlotDto = PlotDto { x: 2, y: 4, size: lithia_validation::plot::SizeDto { w: 3, h: 4 } };
    assert_eq!((*x_of(&written), written.y, written.size.w), (2, 4, 3));
}

/// The sub-node `x` of any view of the other crate's type.
fn x_of<V: PlotFields>(view: &V) -> &V::X {
    view.x()
}
