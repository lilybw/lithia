// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A user's own impls on a named type: inherent methods, a trait of theirs for every kind, `PartialEq`, and
// `Display` for a type whose host-node holds `()`, which `types!()` gives none that could conflict (spec §4.3).
#![deny(warnings)]

use std::fmt;

use lithia::{Kind, node};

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
    fn kind_name(&self) -> &'static str;
}

impl<K: Kind> Shape for Rect<K> {
    fn kind_name(&self) -> &'static str {
        std::any::type_name::<K>()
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

fn main() {
    let rect: Rect = make();
    let _ = (rect.kind_name(), rect == make(), rect.to_string());
}
