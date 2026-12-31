// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `types!(…)` puts its attributes on the structs of the views they name, nested ones too, none on a leaf's aliases: a
//! derive for every view skips the handles' own `Clone` and `Debug`, and goes whole on the values' view (spec §4.3).
// `Default` goes on the values' view with every other derive, and `cfg_attr` is read alike.
#![deny(warnings, missing_docs)]

use std::collections::HashSet;
use std::fmt::Debug;
use std::hash::Hash;

use lithia::{SourceHandle, node};

lithia::types!(
    #[derive(Debug)] #[derive(Clone)],
    Dto: #[derive(PartialEq, Eq, Hash, Default)] #[cfg_attr(test, derive(PartialOrd))],
    Accessor: #[doc(alias = "OrderFields")],
);

/// A value that has none of the traits, which a node holds all the same.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Plain;

/// A sub-graph with a sub-node of each role, a nested one, and a named leaf.
fn make(n: &SourceHandle<u32>) -> (Order, Level) {
    let n: SourceHandle<u32> = n.clone();
    let level: Level = node!(4u8);
    let order: Order = node!(
        pub id: u32 = 1,
        pub total: u64 = |id| u64::from(*id.get()) * 10,
        pub seen: u32 = n.accessor(),
        pub size: node!(pub w: u8 = 2, pub label: |w| -> String (pub upper: String) {
            emit { upper: format!("W{}", w.get()) };
            format!("w{}", w.get())
        }),
        pub plain: Plain = Plain,
    );
    (order, level)
}

/// Asks `T` for what the values derive.
fn derived<T: PartialEq + Eq + Hash + Debug + Clone + Default>() {}

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(2);
    let (order, level): (Order, Level) = make(&n);
    derived::<OrderDto>();
    derived::<order::SizeDto>();
    derived::<order::size::LabelDto>();
    let _: Option<HashSet<OrderDto>> = None;
    let blank: OrderDto = OrderDto::default();
    assert_eq!(blank.clone(), blank);
    // A named leaf is its handle's type, which takes no attribute.
    let _: (LevelDto, u8) = (4u8, *level.get());
    // `Clone` and `Debug` are the views of handles' own.
    let view: OrderAccessor = order.accessor();
    let _ = format!("{:?} {:?} {:?}", order.clone(), view, order.setter());
}
