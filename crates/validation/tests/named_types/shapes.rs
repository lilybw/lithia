// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-graphs named by their `let`s, of each form, and an inline module with a `types!()` of its own.

use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

/// A node of fields: a source, a node derived from it, an accessor and a private field.
pub fn pos(start: u32) -> Pos {
    let pos: Pos = node!(
        pub x: u32 = start,
        pub y: u32 = |x| *x.get() * 2,
        pub seen: u32 = x.accessor(),
        hidden: u32 = 7,
    );
    pos
}

/// Reads the private field, which the module of the `node!` reaches.
pub fn hidden(pos: &Pos) -> u32 {
    *pos.hidden.get()
}

/// A position's values, its `pub` sub-nodes', by a struct literal: the private field is none of them.
pub fn values(x: u32) -> PosDto {
    PosDto { x, y: x * 2, seen: x }
}

/// A node of fields of every visibility and a nested sub-graph that is not `pub`: `open` alone is a value.
pub fn sealed() -> Sealed {
    let sealed: Sealed = node!(
        pub open: u32 = 1,
        kept: u32 = 2,
        pub(crate) shared: u32 = 3,
        pub(super) up: u32 = 4,
        inner: node!(b: u8 = 5),
    );
    sealed
}

/// A label of this module, whose name a nested sub-graph's type takes too: `rect::Label`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label(pub String);

/// A node of fields whose fields hold sub-graphs of their own, one in a nested `node!`, one in a field's form;
/// `label`'s own type is this module's `Label`, which the nested type `rect::Label` does not hide.
pub fn rect() -> Rect {
    let rect: Rect = node!(
        pub w: u32 = 2,
        pub size: node!(pub w: u32 = 3, pub h: u32 = |w| *w.get() + 1, { disposed: MASK }),
        pub label: |w| -> Label (pub upper: String) {
            emit { upper: format!("W{}", w.get()) };
            Label(format!("w{}", w.get()))
        },
    );
    rect
}

/// A derived host-node of its own type with outputs, one of them raw and emitted by its plain name.
pub fn till(n: &SourceHandle<u32>) -> Till {
    let n: SourceHandle<u32> = n.clone();
    let till: Till = node!(|n| -> u64 (pub coins: u32, pub r#high: bool) {
        /// It's a hundred cents: rustc and the file's own reading print this `'` apart, and agree all the same.
        fn cents(coins: u32) -> u64 {
            u64::from(coins) * 100
        }
        emit { coins: *n.get(), high: *n.get() > 10 };
        cents(*n.get())
    });
    till
}

/// A source host-node with outputs: its host-node holds `()`, and its outputs are source nodes.
pub fn counter() -> Counter {
    let counter: Counter = node!((pub low: u32, pub high: u32) {
        emit { low: 1, high: 2 };
    });
    counter
}

/// A named site inside another node's body, which makes it on each run.
pub fn inside(n: &SourceHandle<u32>) -> DerivedHandle<u32> {
    let n: SourceHandle<u32> = n.clone();
    node!(|n| {
        let made: Made = node!(pub a: u32 = 1);
        *made.a.get() + *n.get()
    })
}

/// A shop, whose method names a sub-graph inside a node's body that captures `self`.
#[derive(Clone)]
pub struct Shop {
    /// What each stock starts at.
    pub base: u32,
}

impl Shop {
    /// The body renames `self` in the call nested in it, which is still the call its file has.
    pub fn stocked(&self, n: &SourceHandle<u32>) -> DerivedHandle<u32> {
        let n: SourceHandle<u32> = n.clone();
        node!(|n| {
            let stock: Stock = node!(pub a: u32 = self.base);
            *stock.a.get() + *n.get()
        })
    }
}

/// A module of its own, whose sites its own `types!()` names.
pub mod inner {
    use lithia::node;

    lithia::types!();

    /// A point, named in this module.
    pub fn point() -> Point {
        let point: Point = node!(pub a: u8 = 1);
        point
    }

    /// A sub-graph whose types are spelled by `self::` and `super::` paths, and whose fields are visible to
    /// this module's parent, as written: the types' module resolves both as this module does.
    pub fn spelled() -> Spelled {
        let spelled: Spelled = node!(
            pub(super) label: super::Label = super::Label("a".to_owned()),
            pub(in crate::shapes) own: self::Own = self::Own(2),
            kept: u8 = 3,
        );
        let _: u8 = *spelled.kept.get();
        spelled
    }

    /// A value of this module, spelled `self::Own` at a field.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Own(pub u8);
}

/// Reads the fields the inner module made visible to this one.
pub fn spelled_fields() -> (Label, inner::Own) {
    let spelled: inner::Spelled = inner::spelled();
    ((*spelled.label.get()).clone(), (*spelled.own.get()).clone())
}
