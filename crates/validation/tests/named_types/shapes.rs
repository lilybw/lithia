// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-graphs named by their `let`s, of each form, and an inline module with a `types!()` of its own.

use lithia::{DerivedNode, SourceNode, node};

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

/// A label of this module, whose name a nested sub-graph's type takes too: `rect::Label`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label(pub String);

/// A node of fields whose fields hold sub-graphs of their own, one in a nested `node!`, one in a field's form;
/// `label`'s own type is this module's `Label`, which the nested type `rect::Label` does not hide.
pub fn rect() -> Rect {
    let rect: Rect = node!(
        pub w: u32 = 2,
        pub size: node!(pub w: u32 = 3, pub h: u32 = |w| *w.get() + 1, { disposed: MASK }),
        pub label: |w|: Label (pub upper: String) {
            emit { upper: format!("W{}", w.get()) };
            Label(format!("w{}", w.get()))
        },
    );
    rect
}

/// A derived host-node of its own type with outputs, one of them raw and emitted by its plain name.
pub fn till(n: &SourceNode<u32>) -> Till {
    let n: SourceNode<u32> = n.clone();
    let till: Till = node!(|n|: u64 (pub coins: u32, pub r#high: bool) {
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
pub fn inside(n: &SourceNode<u32>) -> DerivedNode<u32> {
    let n: SourceNode<u32> = n.clone();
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
    pub fn stocked(&self, n: &SourceNode<u32>) -> DerivedNode<u32> {
        let n: SourceNode<u32> = n.clone();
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
}
