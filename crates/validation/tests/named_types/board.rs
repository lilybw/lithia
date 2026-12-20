// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Another module, which names the types of `shapes` in its signatures.

use lithia::{Accessor, DerivedNode, SourceNode, Unsettable};

use crate::leaves::{BarAccessor, BarDto};
use crate::shapes::{PosAccessor, PosDto, PosFields, PosSetter, Rect, rect};

/// Reads a position through its read-only view.
pub fn sum(pos: &PosAccessor) -> u32 {
    let x: &Accessor<u32> = &pos.x;
    let y: &DerivedNode<u32> = &pos.y;
    *x.get() + *y.get()
}

/// Writes a position through its set-only view; its derived field cannot be set.
pub fn move_to(pos: &PosSetter, x: u32) {
    let _: &Unsettable<u32> = &pos.y;
    let _: &Unsettable<u32> = &pos.seen;
    pos.x.set(x);
}

/// A field of any view of the type, by its trait.
pub fn x_of<V: PosFields>(pos: &V) -> &V::X {
    pos.x()
}

/// A nested sub-graph's type, `rect::Size`, from another module.
pub fn size() -> crate::shapes::rect::Size {
    let rect: Rect = rect();
    let w: &SourceNode<u32> = &rect.size.w;
    assert_eq!(*w.get(), 3);
    rect.size
}

/// A named leaf's read-only view, `leaves::BarAccessor`, from another module.
pub fn bar_of(bar: &BarAccessor) -> u32 {
    *bar.get()
}

/// The values of a position, a nested type and a named leaf, each its sub-node's value.
pub fn values(pos: &PosDto, size: &rect::SizeDto, bar: BarDto) -> [u32; 6] {
    [pos.x, pos.y, pos.seen, size.w, size.h, bar]
}
