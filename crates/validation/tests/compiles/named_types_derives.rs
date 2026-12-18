// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `types!(…)` puts the attributes it is given on every struct it defines, nested ones too, and none on a named
//! leaf's alias; a derive holds for each kind whose values or handles have the trait, `Clone` and `Debug` are
//! the types' own, and a type holding values that lack a trait builds all the same (spec §4.3).
#![deny(warnings, missing_docs)]

use std::collections::HashSet;
use std::fmt::Debug;
use std::hash::Hash;

use lithia::{Accessor, DTO, SourceNode, node};

lithia::types!(#[derive(PartialEq, Eq, Hash, Debug)] #[derive(Clone)] #[cfg_attr(test, derive(PartialOrd))]);

/// A value that has none of the traits, which a node holds all the same.
pub struct Opaque;

/// A sub-graph with a sub-node of each role, a nested one, and a named leaf.
fn make(n: &SourceNode<u32>) -> (Order, Level) {
    let n: SourceNode<u32> = n.clone();
    let level: Level = node!(4u8);
    let order: Order = node!(
        pub id: u32 = 1,
        pub total: u64 = |id| u64::from(*id.get()) * 10,
        pub seen: u32 = n.accessor(),
        pub size: node!(pub w: u8 = 2, pub label: |w|: String (pub upper: String) {
            emit { upper: format!("W{}", w.get()) };
            format!("w{}", w.get())
        }),
    );
    (order, level)
}

/// A sub-graph that holds a value of none of the traits.
fn held() -> Held {
    let held: Held = node!(pub opaque: Opaque = Opaque);
    held
}

/// Asks `T` for what the types derive.
fn derived<T: PartialEq + Eq + Hash + Debug>() {}

#[lithia::main]
async fn main() {
    let n: SourceNode<u32> = node!(2);
    let (order, level): (Order, Level) = make(&n);
    derived::<Order<DTO>>();
    derived::<order::Size<DTO>>();
    derived::<order::size::Label<DTO>>();
    let _: Option<HashSet<Order<DTO>>> = None;
    // A named leaf is its handle's type, which takes no attribute.
    let _: (Level<DTO>, u8) = (4u8, *level.get());
    let _: fn() -> Held = held;
    // `Clone` and `Debug` are the types' own, for every kind.
    let view: Order<Accessor> = order.accessor();
    let _ = format!("{:?} {:?}", order.clone(), view);
}
