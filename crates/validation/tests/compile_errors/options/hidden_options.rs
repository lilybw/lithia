// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The options an outer `node!` gives the nodes of its fields are its own: a user cannot set a node's name and
// node path, its type or its value's type, written in place or by a `macro_rules!` (spec §3.2, §4.6).

use lithia::{SourceNode, node};

macro_rules! spoofed {
    () => {
        node!(5u32, { __lithia_name: ("Spoofed", "app@spoofed") })
    };
}

fn main() {
    let _a: SourceNode<u32> = node!(5u32, { __lithia_name: ("Spoofed", "app@spoofed") });
    let _b: SourceNode<u32> = node!(5u32, { __lithia_holds: ::core::marker::PhantomData::<u32> });
    let _c = node!(pub x: u32 = 1, { __lithia_type: String });
    let _d: SourceNode<u32> = spoofed!();
    let _e: SourceNode<u32> = node!(5u32, { __name: ("Spoofed", "app@spoofed") });
}
