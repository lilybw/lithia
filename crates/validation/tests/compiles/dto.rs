// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A named type's `DTO` kind holds each sub-node's value, whatever its role, in nested types and named leaves
//! too; it is `Clone` only where what it holds is, so a type of a value that is not `Clone` builds (spec §4.3).
#![deny(warnings, missing_docs)]

use std::fmt::Debug;

use lithia::{DTO, Generated, SourceNode, node};

lithia::types!();

/// A value that is neither `Clone` nor `Debug`, which a node holds all the same.
pub struct Opaque;

/// A sub-graph with a sub-node of each role, a sub-graph given by name, a nested one and an `Opaque`.
fn make(n: &SourceNode<u32>) -> Order {
    let n: SourceNode<u32> = n.clone();
    let size: Size = node!(pub w: 3u8);
    let order: Order = node!(
        pub id: u32 = 1,
        pub total: u64 = |id| u64::from(*id.get()) * 10,
        pub seen: u32 = n.accessor(),
        pub size: size,
        pub label: |id|: String (pub upper: String) {
            emit { upper: format!("#{}", id.get()) };
            format!("{}", id.get())
        },
        pub opaque: Opaque = Opaque,
    );
    order
}

/// Each field of an `Order<DTO>`, as the value its sub-node holds.
fn values(order: &Order<DTO>) -> (u32, u64, u32, u8, &String, &Opaque) {
    (order.id, order.total, order.seen, order.size.w, &order.label.upper, &order.opaque)
}

/// Asks `T` to be `Clone` and `Debug`.
fn clone_and_debug<T: Clone + Debug>() {}

#[lithia::main]
async fn main() {
    let n: SourceNode<u32> = node!(2);
    let order: Order = make(&n);
    let _: fn(&Order<DTO>) -> (u32, u64, u32, u8, &String, &Opaque) = values;
    let count: Count = node!(4u32);
    let _: (Count<DTO>, u32) = (5u32, *count.get());
    // Values that are `Clone` and `Debug` make a type that is; an `Order` holds handles, which always are.
    clone_and_debug::<Size<DTO>>();
    clone_and_debug::<order::Label<DTO>>();
    clone_and_debug::<Order>();
    let _: Order = order.clone();
    assert_eq!((<Order<DTO> as Generated>::NAME, <Order<DTO> as Generated>::URL), (order.name(), order.url()));
}
