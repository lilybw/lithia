// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Named sub-graph and leaf types across real modules: each module's `types!()` defines the types its
//! `let`s name, which other modules write in signatures, with their views `Pos<Accessor>` and
//! `Pos<Setter>`; a named sub-graph does what an unnamed one does, a named leaf is its handle's type, and
//! a field given by name holds what its binding says, a clone of the handle where it is given a reference
//! (spec §3.7, §4.3).
#![deny(warnings)]

mod board;
mod branches;
mod derived;
mod foreign;
mod included;
mod inferred;
mod leaves;
mod library;
mod runtime;
mod shapes;

use std::any::TypeId;
use std::fmt::Debug;
use std::hash::Hash;

use lithia::{Accessor, DTO, DerivedNode, Generated, Readable, Ref, Setter, SourceNode, Status, node};

use shapes::{Counter, Pos, Rect, Till};

/// Asks `T` for every trait `derived`'s types derive.
fn derives_all<T: Copy + PartialEq + Eq + PartialOrd + Ord + Hash + Debug>() {}

/// `Clone` and `Debug`, which every named type has where what it holds does.
fn clone_and_debug<T: Clone + Debug>() {}

#[lithia::test]
async fn derives_given_to_types_hold_where_what_a_kind_holds_has_them() {
    // Values, of every role, nested, and of another module's type that derives them too.
    derives_all::<derived::Order<DTO>>();
    derives_all::<derived::order::Size<DTO>>();
    derives_all::<derived::parts::Part<DTO>>();
    derives_all::<derived::parts::part::Tag<DTO>>();
    let _: fn(&derived::Order<DTO>) -> u8 = |order: &derived::Order<DTO>| order.size.w + order.part.tag.code;
    // `Clone` and `Debug` are the types' own, so deriving them changes nothing, and handles have them.
    clone_and_debug::<derived::Order>();
    clone_and_debug::<derived::Order<Accessor>>();
    clone_and_debug::<derived::Holder<DTO>>();
    let n: SourceNode<u32> = node!(2);
    let order: derived::Order = derived::order(&n);
    let holder: derived::Holder = derived::holder();
    lithia::flush().await;
    assert_eq!(
        format!("{:?}", order.part.tag.clone()).split_once(' ').map(|(name, _): (&str, &str)| name),
        Some("part::Tag")
    );
    assert_eq!((*order.total.get(), *order.part.weight.get(), *holder.bare.b.get()), (10, 3, 1));
}

/// `Generated`'s constants, read through a bound.
fn route<G: Generated>(_: &G) -> &'static str {
    G::URL
}

#[lithia::test]
async fn a_named_type_is_written_in_signatures_with_its_views() {
    let pos: Pos = shapes::pos(1);
    lithia::flush().await;
    assert_eq!((*pos.x.get(), *pos.y.get(), *pos.seen.get()), (1, 2, 1));
    assert_eq!(shapes::hidden(&pos), 7);

    let view: Pos<Accessor> = pos.accessor();
    assert_eq!(board::sum(&view), 3);
    let set: Pos<Setter> = pos.setter();
    board::move_to(&set, 4);
    lithia::flush().await;
    assert_eq!(board::sum(&view), 12);
    let x: &SourceNode<u32> = board::x_of(&pos);
    let x_view: &Accessor<u32> = board::x_of(&view);
    assert_eq!((*x.get(), *x_view.get(), *pos.seen.get()), (4, 4, 4));
}

/// `board::values`, which reads plain values from a type with a sub-node of each role, a nested type and a leaf.
type Values = fn(&Pos<DTO>, &shapes::rect::Size<DTO>, leaves::Bar<DTO>) -> [u32; 6];

#[lithia::test]
async fn the_dto_kind_holds_each_sub_nodes_value() {
    let _: Values = board::values;
    assert_eq!(TypeId::of::<leaves::Bar<DTO>>(), TypeId::of::<u32>());
    assert_eq!(
        (<Pos<DTO> as Generated>::NAME, <Pos<DTO> as Generated>::URL),
        (<Pos as Generated>::NAME, <Pos as Generated>::URL)
    );
}

/// The site a node's failure carries, once its body has panicked: its name and URL.
fn failed_at(node: &impl Readable) -> (&'static str, &'static str) {
    match lithia::status(node) {
        Status::Failed(failure) => (failure.site.name, failure.site.url),
        other => panic!("the body panicked, yet the node is {other:?}"),
    }
}

#[lithia::test]
async fn a_named_sites_url_is_its_types() {
    let n: SourceNode<u32> = node!(1);
    let (failing, held, leafy): (runtime::Failing, runtime::Held, runtime::Leafy) = runtime::failing(&n);
    lithia::flush().await;
    // A named sub-graph's host-node and a nested type's carry their types' names and URLs.
    let types: [(&str, &str); 2] = [
        (<runtime::Failing as Generated>::NAME, <runtime::Failing as Generated>::URL),
        (held.inner.name(), held.inner.url()),
    ];
    assert_eq!([failed_at(&failing), failed_at(&held.inner)], types);
    assert_eq!(types[1].0, "held::Inner");
    // A field's node takes its outer's name and URL with its field's, and a named leaf its type's name.
    assert_eq!(failed_at(&held.x), ("HeldX", &*format!("{}/x", held.url())));
    assert_eq!(failed_at(&leafy), ("Leafy", "named_types::runtime/failing/leafy"));
}

#[lithia::test]
async fn a_named_type_has_its_host_nodes_operations() {
    let n: SourceNode<u32> = node!(3);
    let till: Till = shapes::till(&n);
    lithia::flush().await;
    let host: &DerivedNode<u64> = till.host();
    let value: Ref<u64> = till.get();
    assert_eq!((*value, *host.get(), *till.coins.get(), *till.r#high.get()), (300, 300, 3, false));
    assert!(matches!(lithia::status(&till), Status::Ready));
    // A dependency on the named sub-graph, its host-node, and on one of its outputs.
    let doubled: DerivedNode<u64> = node!(|till| *till.get() * 2);
    let coins: DerivedNode<u32> = node!(|till.coins as coins| *coins.get() + 1);
    // A body capturing the sub-graph reads it as it would an unnamed one; `till` runs before `doubled`.
    let captured: DerivedNode<bool> = node!(|doubled| *doubled.get() > 0 && *till.r#high.get());
    n.set(12);
    lithia::flush().await;
    assert_eq!((*doubled.get(), *coins.get(), *captured.get()), (2400, 13, true));
    assert_eq!(format!("{till}"), "1200");

    let counter: Counter = shapes::counter();
    let unit: Ref<()> = counter.get();
    assert_eq!((*unit, *counter.low.get(), *counter.high.get()), ((), 1, 2));
    counter.set(());
    counter.update(|_: &()| ());
    counter.setter().set(());
    counter.low.set(5);
    let low: &SourceNode<u32> = &counter.low;
    assert_eq!(*low.get(), 5);
    let counter: Counter = counter.scoped();
    assert_eq!(*counter.high.get(), 2);
}

#[lithia::test]
async fn a_named_type_tells_its_name_route_and_sub_nodes() {
    let pos: Pos = shapes::pos(1);
    assert_eq!(pos.name(), "Pos");
    assert!(pos.url().ends_with("named_types::shapes/pos/pos"), "{}", pos.url());
    assert_eq!(route(&pos), pos.url());
    assert_eq!(pos.subtles(), ["x", "y", "seen", "hidden"]);
    assert!(pos.site().contains("shapes.rs:"), "{}", pos.site());
    let view: Pos<Accessor> = pos.accessor();
    assert_eq!((view.name(), pos.setter().subtles().len()), ("Pos", 4));

    let rect: Rect = shapes::rect();
    lithia::flush().await;
    assert_eq!(rect.subtles(), ["w", "size", "label"]);
    assert_eq!((rect.size.name(), rect.label.name()), ("rect::Size", "rect::Label"));
    assert!(rect.size.url().ends_with("shapes/rect/rect/size"), "{}", rect.size.url());
    assert_eq!(
        (*rect.size.h.get(), (*rect.label.get()).clone(), (*rect.label.upper.get()).clone()),
        (4, shapes::Label("w2".to_owned()), "W2".to_owned())
    );
    let size: shapes::rect::Size = board::size();
    lithia::flush().await;
    assert_eq!(*size.h.get(), 4);
    let read: shapes::rect::Size<Accessor> = rect.accessor().size;
    assert_eq!(*read.w.get(), 3);

    let n: SourceNode<u32> = node!(2);
    let inside: DerivedNode<u32> = shapes::inside(&n);
    let stocked: DerivedNode<u32> = shapes::Shop { base: 5 }.stocked(&n);
    lithia::flush().await;
    assert_eq!((*inside.get(), *stocked.get()), (3, 7));

    assert_eq!(shapes::spelled_fields(), (shapes::Label("a".to_owned()), shapes::inner::Own(2)));
    let point: shapes::inner::Point = shapes::inner::point();
    assert_eq!((point.name(), *point.a.get()), ("Point", 1));
    assert!(point.url().ends_with("shapes::inner/point/point"), "{}", point.url());
}

#[lithia::test]
async fn code_generic_over_generated_takes_a_named_sub_graph_and_an_unnamed_one_alike() {
    let named: Pos = shapes::pos(1);
    let unnamed = node!(x: 1u32, y: 2u32);
    // The same caller, `route`, for both; an unnamed sub-graph answers by its struct's constants.
    assert!(route(&named).ends_with("shapes/pos/pos"), "{}", route(&named));
    assert!(
        route(&unnamed)
            .ends_with("/code_generic_over_generated_takes_a_named_sub_graph_and_an_unnamed_one_alike/unnamed")
    );
    assert_eq!(route(&unnamed.accessor()), route(&unnamed));
    assert_eq!(route(&named.accessor()), route(&named));
}

#[lithia::test]
async fn a_field_given_by_name_holds_the_handle_and_type_its_binding_says() {
    let joined: inferred::Joined = inferred::joined(2);
    lithia::flush().await;
    let start: &SourceNode<u32> = &joined.start;
    let doubled: &DerivedNode<u32> = &joined.doubled;
    let twice: &DerivedNode<u32> = &joined.twice;
    let read: &Accessor<u32> = &joined.read;
    let five: &SourceNode<u64> = &joined.five;
    let size: &inferred::Size = &joined.size;
    let tripled: &DerivedNode<u32> = &joined.tripled;
    let (seen, again): (&Accessor<u32>, &Accessor<u32>) = (&joined.seen, &joined.again);
    assert_eq!((*start.get(), *doubled.get(), *twice.get(), *read.get()), (2, 4, 4, 2));
    assert_eq!((*five.get(), *size.h.get(), *tripled.get(), *seen.get(), *again.get()), (5, 4, 6, 2, 2));
    assert_eq!(joined.subtles(), ["start", "doubled", "twice", "read", "five", "size", "tripled", "seen", "again"]);
    // A named sub-graph held by name is its own type in the views too.
    let view: inferred::Joined<Accessor> = joined.accessor();
    let w: &Accessor<u8> = &view.size.w;
    let setter: inferred::Joined<Setter> = joined.setter();
    setter.start.set(7);
    setter.size.w.set(9);
    lithia::flush().await;
    assert_eq!((*w.get(), *size.h.get(), *seen.get(), *view.start.get()), (9, 10, 7, 7));
    assert_eq!(size.name(), "Size");

    // A field given an existing derived node holds it as one, where it was taken for a source node.
    let n: SourceNode<u32> = node!(3);
    let pos: inferred::Pos = inferred::existing(&n);
    lithia::flush().await;
    let y: &DerivedNode<u32> = &pos.y;
    assert_eq!((*pos.x.get(), *y.get()), (1, 6));
    n.set(5);
    lithia::flush().await;
    assert_eq!(*y.get(), 10);
}

#[lithia::test]
async fn a_field_given_a_reference_holds_a_clone_of_the_handle_it_refers_to() {
    let n: SourceNode<u32> = node!(2);
    let doubled: DerivedNode<u32> = node!(|n| *n.get() * 2);
    let joined: inferred::Joined = inferred::joined(1);
    let referenced: inferred::Referenced = inferred::referenced(&n, &doubled, &&doubled, &joined.size);
    lithia::flush().await;
    // Each field is the node referred to, not one made from it: its id, creator and site are the same.
    assert_eq!(format!("{:?}", referenced.n), format!("{n:?}"));
    let fields: [&DerivedNode<u32>; 5] =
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
    let handle: &SourceNode<u32> = &bar;
    assert_eq!((*handle.get(), leaves::read(&bar.accessor())), (5, 5));
    leaves::write(&bar.setter(), 6);
    assert_eq!(board::bar_of(&bar.accessor()), 6);

    // A cast and a typed closure say the values' types.
    let (count, doubled): (leaves::Count, leaves::Doubled) = leaves::counted(300);
    let (count, doubled): (SourceNode<u32>, DerivedNode<u64>) = (count, doubled);
    lithia::flush().await;
    assert_eq!((*count.get(), *doubled.get()), (300, 600));

    let n: SourceNode<u32> = node!(1);
    let (arrowed, initial, fetched, seen, keyed, followed): (
        leaves::Arrowed,
        leaves::Initial,
        leaves::Fetched,
        leaves::Seen,
        leaves::Keyed,
        leaves::Followed,
    ) = leaves::others(&n);
    let _: (&DerivedNode<u32>, &DerivedNode<u32>, &SourceNode<u8>) = (&arrowed, &initial, &fetched);
    let _: (&Accessor<u32>, &SourceNode<i64>, &DerivedNode<u32>) = (&seen, &keyed, &followed);
    n.set(4);
    lithia::flush().await;
    assert_eq!((*arrowed.get(), *initial.get(), *fetched.get(), *seen.get()), (5, 6, 7, 4));
    assert_eq!((*keyed.get(), *followed.get()), (3, 12));
    // A derived leaf's set-only view cannot set it.
    let _: fn(leaves::Doubled<Setter>) -> lithia::Unsettable<u64> = |view: leaves::Doubled<Setter>| view;
}

#[lithia::test]
async fn a_field_holds_a_cast_or_a_named_leaf_given_by_name() {
    let given: leaves::Bar = leaves::bar();
    let casted: leaves::Casted = leaves::casted(70_000, &given);
    let (low, count, held): (&SourceNode<u32>, &SourceNode<u16>, &SourceNode<u32>) =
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
    // Every branch is the one site its `let` names: one name, one route.
    assert_eq!((route(&wide), route(&narrow)), ("named_types::branches/pick/pick", "named_types::branches/pick/pick"));
    let routes: Vec<&str> = choices.iter().map(route).collect();
    assert_eq!(routes, ["named_types::branches/choose/choice"; 3]);
}

#[lithia::test]
async fn a_field_holds_a_named_type_of_another_module_by_its_path() {
    let holds: foreign::Holds = foreign::holds();
    let up: foreign::inner::Up = foreign::inner::up();
    lithia::flush().await;
    let (m, w, l): (&foreign::other::Elsewhere, &foreign::other::Elsewhere, &foreign::other::Level) =
        (&holds.m, &holds.w, &holds.l);
    let k: &SourceNode<u16> = &holds.k;
    assert_eq!((*m.a.get(), *w.a.get(), *l.get(), *k.get(), *up.m.a.get()), (1, 2, 3, 3, 4));
    // The view holds the other module's type in the same kind.
    let view: foreign::Holds<Accessor> = holds.accessor();
    let inner: &foreign::other::Elsewhere<Accessor> = &view.m;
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
    let routes: Vec<&str> = rows.iter().map(route).collect();
    assert_eq!(routes, ["named_types::runtime/rows/row"; 3]);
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
    let view: Arc<runtime::Row<Accessor>> = Arc::new(map["r2"].accessor());
    let other: Arc<runtime::Row<Accessor>> = Arc::clone(&view);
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
    let c: &SourceNode<u8> = &outer.mid.inner.c;
    let lo: &DerivedNode<u8> = &outer.mid.split.lo;
    assert_eq!((*c.get(), deepest(&outer.mid.inner), *lo.get()), (3, 4, 0));
    let view: runtime::Outer<Accessor> = outer.accessor();
    let inner: &runtime::outer::mid::Inner<Accessor> = &view.mid.inner;
    assert_eq!(*inner.c.get(), 3);
    let set: runtime::outer::mid::Inner<Setter> = outer.setter().mid.inner;
    set.c.set(7);
    lithia::flush().await;
    assert_eq!(deepest(&outer.mid.inner), 8);
    let names: [&str; 4] = [outer.name(), outer.mid.name(), outer.mid.inner.name(), outer.mid.split.name()];
    assert_eq!(names, ["Outer", "outer::Mid", "outer::mid::Inner", "outer::mid::Split"]);
    assert_eq!(outer.mid.inner.url(), "named_types::runtime/tree/outer/mid/inner");
}
