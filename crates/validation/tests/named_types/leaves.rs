// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Leaves named by their `let`: each name is its handle's type, `Bar` a `SourceNode<u32>` and `Bar<Accessor>`
//! and `Bar<Setter>` its views, the value's type read from a suffix, a cast, a typed closure, a typed `init`
//! or a binding; fields given a cast or a named leaf.

use lithia::{Accessor, DerivedNode, Setter, SourceNode, node};

lithia::types!();

/// A source leaf of a literal with a suffix.
pub fn bar() -> Bar {
    let bar: Bar = node!(5u32);
    bar
}

/// A source leaf of a cast, and a derived leaf of the type written after its parameters.
pub fn counted(start: u64) -> (Count, Doubled) {
    let count: Count = node!(start as u32);
    let doubled: Doubled = node!(|count|: u64 { u64::from(*count.get()) * 2 });
    (count, doubled)
}

/// Leaves whose types come from an arrow, an `init`, an accessor, a key's value and a binding.
pub fn others(n: &SourceNode<u32>) -> (Arrowed, Initial, Fetched, Seen, Keyed, Followed) {
    let n: SourceNode<u32> = n.clone();
    let arrowed: Arrowed = node!(|n| -> u32 { *n.get() + 1 });
    let initial: Initial = node!(|n| *n.get() + 2, { init: 0u32 });
    let fetched: Fetched = node!(async { 7u8 }, { init: 0u8 });
    let seen: Seen = node!(n.accessor());
    let keyed: Keyed = node!(3i64, { key: 1u8 });
    let tripled: DerivedNode<u32> = node!(|n| *n.get() * 3);
    let followed: Followed = node!(tripled);
    (arrowed, initial, fetched, seen, keyed, followed)
}

/// Reads a source leaf through its read-only view.
pub fn read(bar: &Bar<Accessor>) -> u32 {
    *bar.get()
}

/// Writes a source leaf through its set-only view.
pub fn write(bar: &Bar<Setter>, value: u32) {
    bar.set(value);
}

/// A named sub-graph whose fields are a cast and named leaves given by name, one by a parameter of its type.
pub fn casted(start: u64, given: &Bar) -> Casted {
    let count: Small = node!(start as u16);
    let casted: Casted = node!(pub low: start as u32, pub count: count, pub given: given);
    casted
}
