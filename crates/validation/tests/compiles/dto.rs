// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A named type's values, `OrderDto`, hold each `pub` sub-node's value, whatever its role, in nested types and named
//! leaves too, and no host-node's value nor anything not `pub`, so they may hold nothing: plain data, written by a
//! struct literal; it has no `Clone` or `Debug` of its own, so it holds a value that is neither (spec §4.3).
#![deny(warnings, missing_docs)]

use std::fmt::Debug;

use lithia::{Generated, SourceNode, Views, node};

lithia::types!();

/// A value that is neither `Clone` nor `Debug`, which a node holds all the same.
pub struct Opaque;

/// A sub-graph with a sub-node of each role, a sub-graph given by name, a nested one and an `Opaque`, and sub-nodes
/// that are not `pub`, a nested sub-graph among them.
fn make(n: &SourceNode<u32>) -> Order {
    let n: SourceNode<u32> = n.clone();
    let size: Size = node!(pub w: 3u8);
    let order: Order = node!(
        pub id: u32 = 1,
        pub total: u64 = |id| u64::from(*id.get()) * 10,
        pub seen: u32 = n.accessor(),
        pub size: size,
        pub label: |id|: String (pub upper: String, lower: String) {
            emit { upper: format!("#{}", id.get()), lower: format!("{}", id.get()) };
            format!("{}", id.get())
        },
        pub opaque: Opaque = Opaque,
        kept: u32 = 2,
        pub(crate) shared: u32 = 3,
        inner: node!(pub a: u8 = 4),
    );
    order
}

/// Each field of an `OrderDto`, as the value its sub-node holds.
fn values(order: &OrderDto) -> (u32, u64, u32, u8, &String, &Opaque) {
    (order.id, order.total, order.seen, order.size.w, &order.label.upper, &order.opaque)
}

/// Asks `T` to be `Clone` and `Debug`.
fn clone_and_debug<T: Clone + Debug>() {}

/// The values of any view, by the link between the views.
fn dto_of<V: Views>(_: &V) -> fn(&V::Dto) -> &V::Dto {
    |dto: &V::Dto| dto
}

#[lithia::main]
async fn main() {
    let n: SourceNode<u32> = node!(2);
    let order: Order = make(&n);
    let label: order::LabelDto = order::LabelDto { upper: "#1".to_owned() };
    let built: OrderDto =
        OrderDto { id: 1, total: 10, seen: 2, size: SizeDto { w: 3 }, label, opaque: Opaque };
    let _ = (values(&built), dto_of(&order)(&built), dto_of(&order.accessor())(&built));
    // A nested sub-graph that is not `pub` still has its values, of its own `pub` sub-nodes.
    let _: order::InnerDto = order::InnerDto { a: 4 };
    let empty: Empty = node!(hidden: u8 = 1);
    let _: (EmptyDto, u8) = (EmptyDto {}, *empty.hidden.get());
    let count: Count = node!(4u32);
    let _: (CountDto, u32) = (5u32, *count.get());
    // An `Order` holds handles, which always are `Clone` and `Debug`.
    clone_and_debug::<Order>();
    clone_and_debug::<OrderAccessor>();
    clone_and_debug::<order::LabelSetter>();
    let _: Order = order.clone();
    let site: &lithia::Site = order.node.site();
    assert_eq!((<OrderDto as Generated>::NAME, <OrderDto as Generated>::PATH), (site.name, site.path));
}
