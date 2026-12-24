// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Named sub-graph and leaf types across real modules: each module's `types!()` defines the types its `let`s and its
//! functions' return types name, which other modules write in signatures, views and trait too (spec §3.7, §4.3).
// A named sub-graph does what an unnamed one does, a named leaf is its handle's type, and a field given by name holds
// what its binding says, a clone of the handle where it is given a reference.
#![deny(warnings)]

mod board;
mod branches;
mod derived;
mod foreign;
mod hook;
mod included;
mod inferred;
mod leaves;
mod library;
mod returned;
mod runtime;
mod shapes;
mod values;

lithia::__linbo_access!("b025d7c6");

use std::any::TypeId;
use std::fmt::Debug;
use std::hash::Hash;

use lithia::{
    Accessor, DerivedHandle, ErrorReader, NodeId, Ref, Setter, Site, SourceHandle, State, SubGraphType, Unsettable,
    Views, node,
};

use shapes::rect::{self, SizeFields};
use shapes::{Counter, Pos, PosAccessor, PosDto, PosFields, PosSetter, Rect, RectFields, Till};

/// Asks `T` for every trait `derived`'s values derive.
fn derives_all<T: Copy + PartialEq + Eq + PartialOrd + Ord + Hash + Debug + Default>() {}

/// `Clone` and `Debug`, which every view of handles has.
fn clone_and_debug<T: Clone + Debug>() {}

#[lithia::test]
async fn derives_given_for_the_values_view_hold_there() {
    // Values, of every role, nested, and of another module's type that derives them too.
    derives_all::<derived::OrderDto>();
    derives_all::<derived::order::SizeDto>();
    derives_all::<derived::parts::PartDto>();
    derives_all::<derived::parts::part::TagDto>();
    let _: fn(&derived::OrderDto) -> u8 = |order: &derived::OrderDto| order.size.w + order.part.tag.code;
    // `Clone` and `Debug` are the views of handles' own, so a derive of them for every view goes on the values only.
    clone_and_debug::<derived::Order>();
    clone_and_debug::<derived::OrderAccessor>();
    clone_and_debug::<derived::OrderSetter>();
    clone_and_debug::<derived::parts::plain::Holder>();
    let blank: derived::OrderDto = Default::default();
    let tag: derived::parts::part::TagDto = derived::parts::part::TagDto { code: 7 };
    let part: derived::parts::PartDto = derived::parts::PartDto { weight: 3, tag };
    let size: derived::order::SizeDto = derived::order::SizeDto { w: 2, h: 4 };
    let built: derived::OrderDto = derived::OrderDto { id: 1, total: 10, seen: 2, size, part };
    assert!(blank < built && blank == derived::OrderDto { part: Default::default(), ..blank });
    assert_eq!(format!("{blank:?}").split_once(' ').map(|(name, _): (&str, &str)| name), Some("OrderDto"));
    let n: SourceHandle<u32> = node!(2);
    let order: derived::Order = derived::order(&n);
    let holder: derived::parts::plain::Holder = derived::parts::plain::holder();
    lithia::flush().await;
    assert_eq!(
        format!("{:?}", order.part.tag.clone()).split_once(' ').map(|(name, _): (&str, &str)| name),
        Some("part::Tag")
    );
    assert_eq!((*order.total.get(), *order.part.weight.get(), *holder.bare.b.get()), (10, 3, 1));
}

/// `SubGraphType`'s constants, read through a bound.
fn node_path<G: SubGraphType>(_: &G) -> &'static str {
    G::PATH
}

#[lithia::test]
async fn a_named_type_is_written_in_signatures_with_its_views() {
    let pos: Pos = shapes::pos(1);
    lithia::flush().await;
    assert_eq!((*pos.x.get(), *pos.y.get(), *pos.seen.get()), (1, 2, 1));
    assert_eq!(shapes::hidden(&pos), 7);

    let view: PosAccessor = pos.accessor();
    assert_eq!(board::sum(&view), 3);
    let set: PosSetter = pos.setter();
    board::move_to(&set, 4);
    lithia::flush().await;
    assert_eq!(board::sum(&view), 12);
    let x: &SourceHandle<u32> = board::x_of(&pos);
    let x_view: &Accessor<u32> = board::x_of(&view);
    assert_eq!((*x.get(), *x_view.get(), *pos.seen.get()), (4, 4, 4));
}

/// `board::values`, which reads plain values from a type with a sub-node of each role, a nested type and a leaf.
type Values = fn(&PosDto, &rect::SizeDto, leaves::BarDto) -> [u32; 6];

#[lithia::test]
async fn the_values_view_holds_each_pub_sub_nodes_value() {
    let _: Values = board::values;
    assert_eq!(board::values(&shapes::values(3), &rect::SizeDto { w: 1, h: 2 }, 4), [3, 6, 3, 1, 2, 4]);
    // Only `pub` sub-nodes are values, so another module's struct literal names them alone, whatever it sees of the
    // others; a nested sub-graph that is not `pub` is left out with all it holds, and values may hold nothing.
    let (written, sealed): (PosDto, shapes::SealedDto) =
        (PosDto { x: 3, y: 6, seen: 3 }, shapes::SealedDto { open: 1 });
    let _: shapes::sealed::InnerDto = shapes::sealed::InnerDto {};
    let made: shapes::Sealed = shapes::sealed();
    lithia::flush().await;
    assert_eq!(
        (board::values(&written, &rect::SizeDto { w: 1, h: 2 }, 4), sealed.open),
        ([3, 6, 3, 1, 2, 4], *made.open.get())
    );
    assert_eq!(made.node.subtle_names(), ["open", "kept", "shared", "up", "inner"]);
    assert_eq!(TypeId::of::<leaves::BarDto>(), TypeId::of::<u32>());
    assert_eq!(
        (<PosDto as SubGraphType>::NAME, <PosDto as SubGraphType>::PATH),
        (<Pos as SubGraphType>::NAME, <Pos as SubGraphType>::PATH)
    );
    // A named leaf's aliases are its handle's views and its value.
    let aliases: [TypeId; 4] = [
        TypeId::of::<leaves::Doubled>(),
        TypeId::of::<leaves::DoubledAccessor>(),
        TypeId::of::<leaves::DoubledSetter>(),
        TypeId::of::<leaves::DoubledDto>(),
    ];
    let handles: [TypeId; 4] = [
        TypeId::of::<DerivedHandle<u64>>(),
        TypeId::of::<Accessor<u64>>(),
        TypeId::of::<Unsettable<u64>>(),
        TypeId::of::<u64>(),
    ];
    assert_eq!(aliases, handles);
    assert_eq!(TypeId::of::<leaves::SeenAccessor>(), TypeId::of::<Accessor<u32>>());
    assert_eq!(TypeId::of::<leaves::BarSetter>(), TypeId::of::<Setter<u32>>());
}

/// The views `V` is linked to, by their types.
fn linked<V: Views<Own: 'static, Accessor: 'static, Setter: 'static, Dto: 'static>>() -> [TypeId; 4] {
    [TypeId::of::<V::Own>(), TypeId::of::<V::Accessor>(), TypeId::of::<V::Setter>(), TypeId::of::<V::Dto>()]
}

#[lithia::test]
async fn every_view_of_a_named_type_is_linked_to_the_others() {
    let views: [TypeId; 4] =
        [TypeId::of::<Pos>(), TypeId::of::<PosAccessor>(), TypeId::of::<PosSetter>(), TypeId::of::<PosDto>()];
    for found in [linked::<Pos>(), linked::<PosAccessor>(), linked::<PosSetter>(), linked::<PosDto>()] {
        assert_eq!(found, views);
    }
    let nested: [TypeId; 4] = [
        TypeId::of::<rect::Size>(),
        TypeId::of::<rect::SizeAccessor>(),
        TypeId::of::<rect::SizeSetter>(),
        TypeId::of::<rect::SizeDto>(),
    ];
    assert_eq!((linked::<rect::SizeSetter>(), linked::<rect::SizeDto>()), (nested, nested));
}

/// The sub-node `x` of any view of `Pos`, by its trait.
fn x_of<V: PosFields>(pos: &V) -> &V::X {
    pos.x()
}

/// The nested sub-graph's sub-node `w` of any view of `Rect`, through its own trait.
fn size_w<V: RectFields>(rect: &V) -> &<V::Size as SizeFields>::W {
    rect.size().w()
}

#[lithia::test]
async fn a_named_types_trait_reaches_each_pub_sub_node_of_every_view() {
    let pos: Pos = shapes::pos(1);
    lithia::flush().await;
    let view: PosAccessor = pos.accessor();
    let (own, read): (&SourceHandle<u32>, &Accessor<u32>) = (x_of(&pos), x_of(&view));
    assert_eq!((*own.get(), *read.get()), (1, 1));
    let set: PosSetter = pos.setter();
    let write: &Setter<u32> = x_of(&set);
    write.set(5);
    let values: PosDto = shapes::values(9);
    let (x, y): (&u32, &DerivedHandle<u32>) = (x_of(&values), pos.y());
    lithia::flush().await;
    assert_eq!((*x, *y.get(), *pos.seen().get()), (9, 10, 5));
    // A nested sub-graph's associated type is bound by its own trait, in every view.
    let rect: Rect = shapes::rect();
    lithia::flush().await;
    let w: &SourceHandle<u32> = size_w(&rect);
    let dto: shapes::RectDto =
        shapes::RectDto { w: 1, size: rect::SizeDto { w: 3, h: 4 }, label: rect::LabelDto { upper: "W".to_owned() } };
    assert_eq!((*w.get(), *size_w(&rect.accessor()).get(), *size_w(&dto)), (3, 3, 3));
}

/// The site a node's failure carries, once its body has panicked, by its error: its name and node path.
fn failed_at(error: ErrorReader) -> (&'static str, &'static str) {
    match &*error.get() {
        Some(failure) => (failure.site.name, failure.site.path),
        None => panic!("the body panicked, yet the node holds no error"),
    }
}

#[lithia::test]
async fn a_named_sites_node_path_is_its_types() {
    let n: SourceHandle<u32> = node!(1);
    let (failing, held, leafy): (runtime::Failing, runtime::Held, runtime::Leafy) = runtime::failing(&n);
    lithia::flush().await;
    // A named sub-graph's host-node and a nested type's carry their types' names and node paths.
    let types: [(&str, &str); 2] = [
        (<runtime::Failing as SubGraphType>::NAME, <runtime::Failing as SubGraphType>::PATH),
        (held.inner.node.site().name, held.inner.node.site().path),
    ];
    assert_eq!([failed_at(failing.node.error()), failed_at(held.inner.node.error())], types);
    assert_eq!(types[1].0, "held::Inner");
    // A field's node takes its outer's name and node path with its field's, and a named leaf its type's name.
    assert_eq!(failed_at(held.x.node.error()), ("HeldX", &*format!("{}.x", held.node.site().path)));
    assert_eq!(failed_at(leafy.node.error()), ("Leafy", "named_types::runtime::failing@leafy"));
}

#[lithia::test]
async fn a_named_type_has_its_host_nodes_operations() {
    let n: SourceHandle<u32> = node!(3);
    let till: Till = shapes::till(&n);
    lithia::flush().await;
    let host: &DerivedHandle<u64> = till.node.handle();
    let value: Ref<u64> = till.node.get();
    assert_eq!((*value, *host.get(), *till.coins.get(), *till.r#high.get()), (300, 300, 3, false));
    assert!(till.node.state().get() == State::Ready);
    // A dependency on the named sub-graph, its host-node, and on one of its outputs.
    let doubled: DerivedHandle<u64> = node!(|till| *till.node.get() * 2);
    let coins: DerivedHandle<u32> = node!(|till.coins as coins| *coins.get() + 1);
    // A body capturing the sub-graph reads it as it would an unnamed one; `till` runs before `doubled`.
    let captured: DerivedHandle<bool> = node!(|doubled| *doubled.get() > 0 && *till.r#high.get());
    n.set(12);
    lithia::flush().await;
    assert_eq!((*doubled.get(), *coins.get(), *captured.get()), (2400, 13, true));
    assert_eq!(format!("{till}"), "1200");

    let counter: Counter = shapes::counter();
    let unit: Ref<()> = counter.node.get();
    assert_eq!((*unit, *counter.low.get(), *counter.high.get()), ((), 1, 2));
    counter.node.set(());
    counter.node.update(|_: &()| ());
    // The set-only view's `node` only writes, as a sub-graph's `setter()` view's does.
    counter.setter().node.set(());
    assert!(counter.setter().node.try_set(()).is_ok());
    counter.low.set(5);
    let low: &SourceHandle<u32> = &counter.low;
    assert_eq!(*low.get(), 5);
    counter.node.scope();
    assert_eq!(*counter.high.get(), 2);
}

#[lithia::test]
async fn a_named_types_node_is_its_host_node_in_the_views_that_read() {
    let n: SourceHandle<u32> = node!(3);
    let till: Till = shapes::till(&n);
    lithia::flush().await;
    // The type and its read-only view hold the host-node as `node`, which reads its value and its site.
    assert_eq!((*till.node.get(), *till.accessor().node.get()), (300, 300));
    assert_eq!(till.node.site(), till.accessor().node.site());
    assert_eq!(till.node.site().path, node_path(&till));
    // Its state and error are its host-node's, and depended on as any node's are.
    assert_eq!((*till.node.state().get(), till.accessor().node.error().get().is_none()), (State::Ready, true));
    let ready: DerivedHandle<bool> = node!(|till.node.state() as state| *state.get() == State::Ready);
    lithia::flush().await;
    assert!(*ready.get());
    let counter: Counter = shapes::counter();
    // A source host-node's `node` writes it, in the type, as its `set` does.
    counter.node.set(());
    assert_eq!(*counter.node.get(), ());
    assert!(std::ptr::eq(counter.node.site(), counter.accessor().node.site()));
}

#[lithia::test]
async fn a_named_type_tells_its_name_node_path_and_sub_nodes() {
    let pos: Pos = shapes::pos(1);
    // Its name, node path and file are its host-node's site's, its subtles its `node`'s.
    let site: &Site = pos.node.site();
    assert_eq!((site.name, site.path), ("Pos", "named_types::shapes::pos@pos"));
    assert_eq!(node_path(&pos), site.path);
    assert_eq!(pos.node.subtle_names(), ["x", "y", "seen", "hidden"]);
    assert_eq!(<PosDto as SubGraphType>::SUBTLE_NAMES, ["x", "y", "seen"]);
    assert!(site.file.ends_with("shapes.rs"), "{site}");
    let view: PosAccessor = pos.accessor();
    assert_eq!((view.node.site().name, <PosSetter as SubGraphType>::SUBTLE_NAMES.len()), ("Pos", 4));

    let rect: Rect = shapes::rect();
    lithia::flush().await;
    assert_eq!(rect.node.subtle_names(), ["w", "size", "label"]);
    assert_eq!((rect.size.node.site().name, rect.label.node.site().name), ("rect::Size", "rect::Label"));
    assert_eq!(rect.size.node.site().path, "named_types::shapes::rect@rect.size");
    assert_eq!(
        (*rect.size.h.get(), (*rect.label.node.get()).clone(), (*rect.label.upper.get()).clone()),
        (4, shapes::Label("w2".to_owned()), "W2".to_owned())
    );
    let size: shapes::rect::Size = board::size();
    lithia::flush().await;
    assert_eq!(*size.h.get(), 4);
    let read: shapes::rect::SizeAccessor = rect.accessor().size.clone();
    assert_eq!(*read.w.get(), 3);

    let n: SourceHandle<u32> = node!(2);
    let inside: DerivedHandle<u32> = shapes::inside(&n);
    let stocked: DerivedHandle<u32> = shapes::Shop { base: 5 }.stocked(&n);
    lithia::flush().await;
    assert_eq!((*inside.get(), *stocked.get()), (3, 7));

    assert_eq!(shapes::spelled_fields(), (shapes::Label("a".to_owned()), shapes::inner::Own(2)));
    let point: shapes::inner::Point = shapes::inner::point();
    assert_eq!((point.node.site().name, *point.a.get()), ("Point", 1));
    assert_eq!(point.node.site().path, "named_types::shapes::inner::point@point");
}

#[lithia::test]
async fn code_generic_over_generated_takes_a_named_sub_graph_and_an_unnamed_one_alike() {
    let named: Pos = shapes::pos(1);
    let unnamed = node!(x: 1u32, y: 2u32);
    // The same caller, `node_path`, for both; an unnamed sub-graph answers by its struct's constants.
    assert_eq!(node_path(&named), "named_types::shapes::pos@pos");
    assert_eq!(
        node_path(&unnamed),
        "named_types::code_generic_over_generated_takes_a_named_sub_graph_and_an_unnamed_one_alike@unnamed"
    );
    assert_eq!(node_path(&unnamed.accessor()), node_path(&unnamed));
    assert_eq!(node_path(&named.accessor()), node_path(&named));
}

#[lithia::test]
async fn a_field_given_by_name_holds_the_handle_and_type_its_binding_says() {
    let joined: inferred::Joined = inferred::joined(2);
    lithia::flush().await;
    let start: &SourceHandle<u32> = &joined.start;
    let doubled: &DerivedHandle<u32> = &joined.doubled;
    let twice: &DerivedHandle<u32> = &joined.twice;
    let read: &Accessor<u32> = &joined.read;
    let five: &SourceHandle<u64> = &joined.five;
    let size: &inferred::Size = &joined.size;
    let tripled: &DerivedHandle<u32> = &joined.tripled;
    let (seen, again): (&Accessor<u32>, &Accessor<u32>) = (&joined.seen, &joined.again);
    assert_eq!((*start.get(), *doubled.get(), *twice.get(), *read.get()), (2, 4, 4, 2));
    assert_eq!((*five.get(), *size.h.get(), *tripled.get(), *seen.get(), *again.get()), (5, 4, 6, 2, 2));
    assert_eq!(
        joined.node.subtle_names(),
        ["start", "doubled", "twice", "read", "five", "size", "tripled", "seen", "again"]
    );
    // A named sub-graph held by name is its own type in the views too.
    let view: inferred::JoinedAccessor = joined.accessor();
    let w: &Accessor<u8> = &view.size.w;
    let setter: inferred::JoinedSetter = joined.setter();
    setter.start.set(7);
    setter.size.w.set(9);
    lithia::flush().await;
    assert_eq!((*w.get(), *size.h.get(), *seen.get(), *view.start.get()), (9, 10, 7, 7));
    assert_eq!(size.node.site().name, "Size");

    // A field given an existing derived node holds it as one, where it was taken for a source node.
    let n: SourceHandle<u32> = node!(3);
    let pos: inferred::Pos = inferred::existing(&n);
    lithia::flush().await;
    let y: &DerivedHandle<u32> = &pos.y;
    assert_eq!((*pos.x.get(), *y.get()), (1, 6));
    n.set(5);
    lithia::flush().await;
    assert_eq!(*y.get(), 10);
}

#[lithia::test]
async fn a_field_given_a_reference_holds_a_clone_of_the_handle_it_refers_to() {
    let n: SourceHandle<u32> = node!(2);
    let doubled: DerivedHandle<u32> = node!(|n| *n.get() * 2);
    let joined: inferred::Joined = inferred::joined(1);
    let referenced: inferred::Referenced = inferred::referenced(&n, &doubled, &&doubled, &joined.size);
    lithia::flush().await;
    // Each field is the node referred to, not one made from it: its id, creator and site are the same.
    assert_eq!(format!("{:?}", referenced.n), format!("{n:?}"));
    let fields: [&DerivedHandle<u32>; 5] =
        [&referenced.derived, &referenced.deep, &referenced.again, &referenced.typed, &referenced.earlier];
    for field in fields {
        assert_eq!(format!("{field:?}"), format!("{doubled:?}"));
    }
    assert_eq!(format!("{:?}", referenced.size), format!("{:?}", joined.size));
    assert_eq!((*referenced.derived.get(), *referenced.read.get()), (4, 2));

    // A write through a field is a write to the node referred to.
    referenced.n.set(5);
    referenced.size.w.set(9);
    lithia::flush().await;
    assert_eq!((*n.get(), *doubled.get(), *referenced.deep.get(), *referenced.read.get()), (5, 10, 10, 5));
    assert_eq!((*joined.size.w.get(), *joined.size.h.get()), (9, 10));
}

#[lithia::test]
async fn a_named_leaf_is_its_handles_type_and_its_views_are_those_of_the_handle() {
    let bar: leaves::Bar = leaves::bar();
    let handle: &SourceHandle<u32> = &bar;
    assert_eq!((*handle.get(), leaves::read(&bar.accessor())), (5, 5));
    leaves::write(&bar.setter(), 6);
    assert_eq!(board::bar_of(&bar.accessor()), 6);

    // A cast and a typed closure say the values' types.
    let (count, doubled): (leaves::Count, leaves::Doubled) = leaves::counted(300);
    let (count, doubled): (SourceHandle<u32>, DerivedHandle<u64>) = (count, doubled);
    lithia::flush().await;
    assert_eq!((*count.get(), *doubled.get()), (300, 600));

    let n: SourceHandle<u32> = node!(1);
    let (arrowed, initial, fetched, seen, keyed, followed): (
        leaves::Arrowed,
        leaves::Initial,
        leaves::Fetched,
        leaves::Seen,
        leaves::Keyed,
        leaves::Followed,
    ) = leaves::others(&n);
    let _: (&DerivedHandle<u32>, &DerivedHandle<u32>, &SourceHandle<u8>) = (&arrowed, &initial, &fetched);
    let _: (&Accessor<u32>, &SourceHandle<i64>, &DerivedHandle<u32>) = (&seen, &keyed, &followed);
    n.set(4);
    lithia::flush().await;
    assert_eq!((*arrowed.get(), *initial.get(), *fetched.get(), *seen.get()), (5, 6, 7, 4));
    assert_eq!((*keyed.get(), *followed.get()), (3, 12));
    // A derived leaf's set-only view cannot set it.
    let _: fn(leaves::DoubledSetter) -> Unsettable<u64> = |view: leaves::DoubledSetter| view;
}

#[lithia::test]
async fn a_field_holds_a_cast_or_a_named_leaf_given_by_name() {
    let given: leaves::Bar = leaves::bar();
    let casted: leaves::Casted = leaves::casted(70_000, &given);
    let (low, count, held): (&SourceHandle<u32>, &SourceHandle<u16>, &SourceHandle<u32>) =
        (&casted.low, &casted.count, &casted.given);
    assert_eq!((*low.get(), *count.get(), *held.get()), (70_000, 4_464, 5));
    // The field holds a clone of the leaf it was given a reference to: the same node.
    given.set(8);
    assert_eq!(*held.get(), 8);
}

#[lithia::test]
async fn one_named_let_over_several_node_calls_builds_one_type() {
    let (wide, narrow): (branches::Pick, branches::Pick) = (branches::pick(true), branches::pick(false));
    let choices: Vec<branches::Choice> = (0..3).map(branches::choose).collect();
    let (high, low): (branches::Level, branches::Level) = (branches::level(true), branches::level(false));
    lithia::flush().await;
    assert_eq!((*wide.w.get(), *narrow.w.get(), *high.get(), *low.get()), (10, 1, 9, 1));
    let heights: Vec<u32> = choices.iter().map(|choice: &branches::Choice| *choice.h.get()).collect();
    assert_eq!(heights, [3, 6, 10]);
    // Every branch is the one site its `let` names: one name, one node path.
    let pick: &str = "named_types::branches::pick@pick";
    assert_eq!((node_path(&wide), node_path(&narrow)), (pick, pick));
    let paths: Vec<&str> = choices.iter().map(node_path).collect();
    assert_eq!(paths, ["named_types::branches::choose@choice"; 3]);
}

#[lithia::test]
async fn a_functions_value_is_named_by_its_return_type() {
    let (wide, narrow): (returned::Spot, returned::Spot) = (returned::spot(true), returned::spot(false));
    let tally: returned::Tally = returned::tally(4);
    let shelf: returned::Shelf = returned::Shop.shelf();
    let (now, later): (returned::Open, returned::Open) = (returned::Shop::open(true), returned::Shop::open(false));
    lithia::flush().await;
    assert_eq!((*wide.h.get(), *narrow.h.get(), *tally.get(), *shelf.items.get()), (11, 2, 4, 3));
    assert_eq!((*now.get(), *later.get()), (true, false));
    let _: (returned::SpotAccessor, returned::ShelfDto) = (wide.accessor(), returned::ShelfDto { items: 3 });
    assert_eq!(TypeId::of::<returned::Tally>(), TypeId::of::<SourceHandle<u64>>());
    assert_eq!(TypeId::of::<returned::OpenDto>(), TypeId::of::<bool>());
    // A function's `return`s and its tail are one site, its node path `@return`.
    let spot: &str = "named_types::returned::spot@return";
    assert_eq!((node_path(&wide), node_path(&narrow)), (spot, spot));
    assert_eq!((wide.node.site().name, node_path(&shelf)), ("Spot", "named_types::returned::Shop::shelf@return"));
}

#[lithia::test]
async fn a_field_written_as_a_node_is_named_by_its_outer_and_its_field() {
    let n: SourceHandle<u32> = node!(1);
    let probe: returned::Probe = returned::probe(&n);
    lithia::flush().await;
    let path: &str = "named_types::returned::probe@return";
    assert_eq!(failed_at(probe.x.node.error()), ("ProbeX", &*format!("{path}.x")));
    assert_eq!(failed_at(probe.size.w.node.error()), ("probe::SizeW", &*format!("{path}.size.w")));
}

#[lithia::test]
async fn a_crate_built_on_lithia_reads_writes_and_subscribes_through_the_hidden_hook() {
    use lithia_access::SubtleRole::{Accessor as A, Derived as D, Source as S};
    use lithia_access::Subtles;

    let spot: hook::Spot = hook::spot(2);
    lithia::flush().await;
    let shown = |list: &[(&str, lithia_access::SubtleRole, &'static str)]| -> Vec<(String, _, &'static str)> {
        list.iter().map(|(path, role, kind): &(&str, _, &'static str)| ((*path).to_owned(), *role, *kind)).collect()
    };
    // Each `pub` subtle, a nested sub-graph's by their path, by the handle each view holds it; `hidden` is left out.
    let own: [(&str, lithia_access::SubtleRole, &'static str); 5] = [
        ("x", S, "source"),
        ("doubled", D, "derived"),
        ("size.w", S, "source"),
        ("size.h", S, "source"),
        ("seen", A, "accessor"),
    ];
    assert_eq!(hook::listed(&spot), shown(&own));
    let read: [(&str, lithia_access::SubtleRole, &'static str); 5] = [
        ("x", S, "accessor"),
        ("doubled", D, "accessor"),
        ("size.w", S, "accessor"),
        ("size.h", S, "accessor"),
        ("seen", A, "accessor"),
    ];
    assert_eq!(hook::listed(&spot.accessor()), shown(&read));
    let set: [(&str, lithia_access::SubtleRole, &'static str); 5] = [
        ("x", S, "setter"),
        ("doubled", D, "unsettable"),
        ("size.w", S, "setter"),
        ("size.h", S, "setter"),
        ("seen", A, "unsettable"),
    ];
    assert_eq!(hook::listed(&spot.setter()), shown(&set));

    // Read into the values, as a derive of linbo's on them would be filled.
    let blank = |x: u32, w: u8| -> hook::SpotDto {
        hook::SpotDto { x, doubled: 0, size: hook::spot::SizeDto { w, h: 4 }, seen: 0 }
    };
    let mut values: hook::SpotDto = blank(0, 0);
    spot.visit_subtles(&mut hook::Reader(&mut values));
    assert_eq!((values.x, values.doubled, values.size.w, values.size.h, values.seen), (2, 4, 3, 4, 2));

    // Subscribe to each subtle: each stream gives its current value first, then each change.
    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel::<String>();
    spot.visit_subtles(&mut hook::Subscriber(sent));
    let mut first: Vec<String> = Vec::new();
    while first.len() < 5 {
        first.push(received.recv().await.expect("a subtle's first value"));
    }
    first.sort();
    assert_eq!(first, ["doubled", "seen", "size.h", "size.w", "x"]);

    // Write values back to the sources, through the set-only view's setters.
    let mut written: hook::SpotDto = blank(5, 7);
    spot.setter().visit_subtles(&mut hook::Writer(&mut written));
    lithia::flush().await;
    assert_eq!((*spot.x.get(), *spot.doubled.get(), *spot.size.w.get(), *spot.seen.get()), (5, 10, 7, 5));
    let mut changed: Vec<String> = Vec::new();
    while !["doubled", "seen", "size.w", "x"].iter().all(|path: &&str| changed.iter().any(|got: &String| got == path)) {
        changed.push(received.recv().await.expect("a subtle's change"));
    }
    assert!(!changed.iter().any(|path: &String| path == "size.h"), "{changed:?}");
}

#[lithia::test]
async fn a_field_holds_a_named_type_of_another_module_by_its_path() {
    let holds: foreign::Holds = foreign::holds();
    let up: foreign::inner::Up = foreign::inner::up();
    lithia::flush().await;
    let (m, w, l): (&foreign::other::Elsewhere, &foreign::other::Elsewhere, &foreign::other::Level) =
        (&holds.m, &holds.w, &holds.l);
    let k: &SourceHandle<u16> = &holds.k;
    assert_eq!((*m.a.get(), *w.a.get(), *l.get(), *k.get(), *up.m.a.get()), (1, 2, 3, 3, 4));
    // The view holds the other module's type in the same kind.
    let view: foreign::HoldsAccessor = holds.accessor();
    let inner: &foreign::other::ElsewhereAccessor = &view.m;
    let level: &Accessor<u16> = &view.l;
    assert_eq!((*inner.a.get(), *level.get()), (1, 3));
    holds.setter().w.a.set(5);
    lithia::flush().await;
    assert_eq!(*holds.w.a.get(), 5);
}

#[lithia::test]
async fn named_types_live_in_collections_tasks_and_threads() {
    use std::collections::HashMap;
    use std::sync::Arc;

    let rows: Vec<runtime::Row> = runtime::rows(3);
    lithia::flush().await;
    let paths: Vec<&str> = rows.iter().map(node_path).collect();
    assert_eq!(paths, ["named_types::runtime::rows@row"; 3]);
    let map: HashMap<String, runtime::Row> =
        rows.into_iter().map(|row: runtime::Row| (format!("r{}", row.x.get()), row)).collect();
    assert_eq!(*map["r2"].y.get(), 20);
    let moved: runtime::Row = map["r1"].clone();
    let task: tokio::task::JoinHandle<u32> = tokio::spawn(async move {
        moved.x.set(5);
        lithia::flush().await;
        *moved.y.get()
    });
    assert_eq!(task.await.expect("the task ends"), 50);
    let view: Arc<runtime::RowAccessor> = Arc::new(map["r2"].accessor());
    let other: Arc<runtime::RowAccessor> = Arc::clone(&view);
    let read: u32 = std::thread::spawn(move || *other.x.get()).join().expect("the thread ends");
    assert_eq!(read, 2);
    let held: Vec<(u8, Option<runtime::Row>)> = vec![(1, Some(map["r0"].clone())), (2, None)];
    assert_eq!(*held[0].1.as_ref().expect("held").y.get(), 0);
}

/// The type nested three deep, by its path.
fn deepest(inner: &runtime::outer::mid::Inner) -> u8 {
    *inner.d.get()
}

#[lithia::test]
async fn types_nested_three_deep_are_written_by_their_paths() {
    let outer: runtime::Outer = runtime::tree();
    lithia::flush().await;
    let c: &SourceHandle<u8> = &outer.mid.inner.c;
    let lo: &DerivedHandle<u8> = &outer.mid.split.lo;
    assert_eq!((*c.get(), deepest(&outer.mid.inner), *lo.get()), (3, 4, 0));
    let view: runtime::OuterAccessor = outer.accessor();
    let inner: &runtime::outer::mid::InnerAccessor = &view.mid.inner;
    assert_eq!(*inner.c.get(), 3);
    let set: runtime::outer::mid::InnerSetter = outer.setter().mid.inner.clone();
    set.c.set(7);
    lithia::flush().await;
    assert_eq!(deepest(&outer.mid.inner), 8);
    let names: [&str; 4] = [
        outer.node.site().name,
        outer.mid.node.site().name,
        outer.mid.inner.node.site().name,
        outer.mid.split.node.site().name,
    ];
    assert_eq!(names, ["Outer", "outer::Mid", "outer::mid::Inner", "outer::mid::Split"]);
    assert_eq!(outer.mid.inner.node.site().path, "named_types::runtime::tree@outer.mid.inner");
}

#[lithia::test]
async fn each_view_of_a_named_type_names_its_host_node_and_each_sub_node_its_own() {
    let pos: Pos = shapes::pos(3);
    let id: NodeId = pos.node.id();
    assert_eq!((pos.accessor().node.id(), pos.setter().node.id(), pos.node.handle().id()), (id, id, id));
    assert_ne!(pos.x.id(), id);
    // A derived host-node's set-only view holds no handle of it, yet its `node` names it, and its outputs theirs.
    let n: SourceHandle<u32> = node!(4);
    let till: Till = shapes::till(&n);
    let set: shapes::TillSetter = till.setter();
    assert_eq!((set.node.id(), set.coins.id(), set.high.id()), (till.node.id(), till.coins.id(), till.high.id()));
    // A sub-node named `id` is the field, and its type's trait's getter, which no inherent method hides: the
    // host-node's identity is its `node`'s.
    let order: derived::Order = derived::order(&n);
    assert_ne!(order.id.id(), order.node.id());
    assert_eq!(derived::OrderFields::id(&order).id(), order.id.id());
    {
        use derived::OrderFields;
        assert_eq!(order.id().id(), order.id.id());
    }
}

#[lithia::test]
async fn a_named_types_set_only_view_has_a_node_that_only_writes() {
    let counter: Counter = shapes::counter();
    let set: shapes::CounterSetter = counter.setter();
    // Its `node` sets and names the host-node, lends its `Setter` and names the subtles, as a sub-graph's
    // `setter()` view's does; it reads nothing.
    set.node.set(());
    assert!(set.node.try_set(()).is_ok());
    let host: &Setter<()> = set.node.handle();
    assert_eq!((set.node.id(), host.id()), (counter.node.id(), counter.node.id()));
    assert_eq!(set.node.subtle_names(), counter.node.subtle_names());
    // A derived host-node's names it by the `Unsettable` it holds, which sets nothing.
    let n: SourceHandle<u32> = node!(4);
    let till: Till = shapes::till(&n);
    let unset: shapes::TillSetter = till.setter();
    let host: &Unsettable<u64> = unset.node.handle();
    assert_eq!((host.id(), unset.node.subtle_names()), (till.node.id(), till.node.subtle_names()));
    // A sub-node named `id` is the field and its trait's getter, which no inherent method of the view hides.
    let order: derived::Order = derived::order(&n);
    let set: derived::OrderSetter = order.setter();
    {
        use derived::OrderFields;
        let id: &Setter<u32> = set.id();
        assert_eq!((id.id(), set.node.id()), (order.id.id(), order.node.id()));
    }
}

#[lithia::test]
async fn a_named_types_values_are_read_from_each_view_that_reads_and_written_back_by_its_setter() {
    let seen: SourceHandle<String> = node!("seen".to_owned());
    let sheet: values::Sheet = values::sheet(&seen);
    lithia::flush().await;
    let expected: values::SheetDto = values::SheetDto {
        a: 1,
        b: 2,
        sum: 3,
        seen: "seen".to_owned(),
        size: values::sheet::SizeDto { w: 3 },
        tag: values::TagDto { code: 7 },
    };
    assert_eq!((sheet.values(), sheet.accessor().values()), (expected.clone(), expected.clone()));
    // Only the `pub` source sub-nodes are written, a nested and another named type's included.
    let written: values::SheetDto = values::SheetDto {
        a: 10,
        b: 20,
        sum: 0,
        seen: "ignored".to_owned(),
        size: values::sheet::SizeDto { w: 30 },
        tag: values::TagDto { code: 40 },
    };
    sheet.setter().set_values(written);
    lithia::flush().await;
    let now: values::SheetDto = sheet.values();
    assert_eq!((now.a, now.b, now.sum, now.seen.as_str(), now.size.w, now.tag.code), (10, 20, 30, "seen", 30, 40));
    // A type whose values are not `Clone` still compiles, without `values()`.
    let _: values::plain::Boxed = values::plain::boxed();
}

/// `set_values()` writes outside a lithia task too, where it gathers its writes in a batch of their own.
#[tokio::test(flavor = "multi_thread")]
async fn set_values_writes_outside_a_lithia_task_too() {
    let seen: SourceHandle<String> = node!(String::new());
    let sheet: values::Sheet = values::sheet(&seen);
    let (both, runs): (DerivedHandle<u32>, std::sync::Arc<std::sync::atomic::AtomicU32>) = values::watched(&sheet);
    lithia::flush().await;
    let before: u32 = runs.load(std::sync::atomic::Ordering::SeqCst);
    let mut written: values::SheetDto = sheet.values();
    (written.a, written.b) = (3, 4);
    sheet.setter().set_values(written);
    lithia::flush().await;
    assert_eq!((*both.get(), runs.load(std::sync::atomic::Ordering::SeqCst) - before), (304, 1));
}

#[lithia::test]
async fn a_sub_graphs_debug_shows_its_name_and_its_nodes_ids_and_no_value() {
    let seen: SourceHandle<String> = node!("4242424".to_owned());
    let sheet: values::Sheet = values::sheet(&seen);
    let ids = |names: &[(&str, NodeId)]| -> String {
        names.iter().map(|(name, id): &(&str, NodeId)| format!("{name}: {id:?}")).collect::<Vec<String>>().join(", ")
    };
    let own: String = ids(&[
        ("node", sheet.node.id()),
        ("a", sheet.a.id()),
        ("b", sheet.b.id()),
        ("sum", sheet.sum.id()),
        ("seen", sheet.seen.id()),
        ("size", sheet.size.node.id()),
        ("tag", sheet.tag.node.id()),
        ("hidden", values::hidden_id(&sheet)),
    ]);
    let (read, set): (values::SheetAccessor, values::SheetSetter) = (sheet.accessor(), sheet.setter());
    assert_eq!(format!("{sheet:?}"), format!("Sheet {{ {own} }}"));
    assert_eq!((format!("{read:?}"), format!("{set:?}")), (format!("Sheet {{ {own} }}"), format!("Sheet {{ {own} }}")));
    assert!(!format!("{sheet:?}{read:?}").contains("4242424"));
    let rect = node!(w: 4242424u32, h: 3u32);
    let shown: String = format!(
        "{} {{ node: {:?}, w: {:?}, h: {:?} }}",
        rect.node.site().name,
        rect.node.id(),
        rect.w.id(),
        rect.h.id()
    );
    assert_eq!((format!("{rect:?}"), format!("{:?}", rect.setter())), (shown.clone(), shown));
}

#[lithia::test]
async fn a_sub_graphs_views_convert_from_a_reference_to_it() {
    let seen: SourceHandle<String> = node!(String::new());
    let sheet: values::Sheet = values::sheet(&seen);
    let read: values::SheetAccessor = (&sheet).into();
    let set: values::SheetSetter = values::SheetSetter::from(&sheet);
    set.a.set(5);
    lithia::flush().await;
    assert_eq!((*read.a.get(), read.node.id(), set.node.id()), (5, sheet.node.id(), sheet.node.id()));
    let rect = node!(w: 2u32, area: |w| *w.get() * 2);
    let view: lithia::SubGraph<_, _> = (&rect).into();
    let _: &Accessor<u32> = &view.area;
    lithia::flush().await;
    assert_eq!(*view.area.get(), 4);
}
