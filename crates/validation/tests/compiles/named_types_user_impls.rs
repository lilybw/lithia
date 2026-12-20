// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A user's own impls on a named type: inherent methods, a trait of theirs for every view by the type's trait,
// `PartialEq`, `Display` for a type whose host-node holds `()`, which `types!()` gives none that could conflict,
// and on the values' view, which is plain data, `Clone`, `Debug`, `Display` and methods of any name (spec §4.3).
#![deny(warnings)]

use std::fmt;

use lithia::node;

lithia::types!();

fn make() -> Rect {
    let rect: Rect = node!(pub w: u32 = 2, pub h: u32 = 3);
    rect
}

impl Rect {
    fn area(&self) -> u32 {
        *self.w.get() * *self.h.get()
    }
}

trait Shape {
    fn view_name(&self) -> &'static str;
}

impl<V: RectFields> Shape for V {
    fn view_name(&self) -> &'static str {
        std::any::type_name::<V>()
    }
}

impl PartialEq for Rect {
    fn eq(&self, other: &Rect) -> bool {
        self.area() == other.area()
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.w.get(), self.h.get())
    }
}

impl Clone for RectDto {
    fn clone(&self) -> Self {
        RectDto { w: self.w, h: self.h }
    }
}

impl fmt::Debug for RectDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RectDto({}x{})", self.w, self.h)
    }
}

impl fmt::Display for RectDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.w, self.h)
    }
}

impl RectDto {
    fn name(&self) -> &'static str {
        "rect"
    }

    fn area(&self) -> u32 {
        self.w * self.h
    }
}

fn main() {
    let rect: Rect = make();
    let _ = (rect.view_name(), rect.accessor().view_name(), rect == make(), rect.to_string());
    let values: RectDto = RectDto { w: 2, h: 3 };
    let _ = (values.view_name(), values.clone(), format!("{values:?} {values}"), values.name(), values.area());
}
