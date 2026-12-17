// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Fields given by name, whose handles and types come from where their values are bound: an existing
//! derived node, an accessor, a source node, a named sub-graph, a typed binding and an earlier field.

use lithia::{Accessor, DerivedNode, SourceNode, node};

lithia::types!();

/// A named sub-graph whose fields name nodes bound before it; only `doubled` spells its value's type.
pub fn joined(start: u32) -> Joined {
    let n: SourceNode<u32> = node!(start);
    let doubled: DerivedNode<u32> = node!(|n| *n.get() * 2);
    let read: Accessor<u32> = n.accessor();
    let five = node!(5u64);
    let size: Size = node!(pub w: 3u8, pub h: |w|: u8 { *w.get() + 1 });
    let joined: Joined = node!(
        pub start: start,
        pub doubled: u32 = doubled.clone(),
        pub twice: doubled.clone(),
        pub read: read,
        pub five: five,
        pub size: size,
        pub tripled: DerivedNode<u32> = |n| *n.get() * 3,
        pub seen: start.accessor(),
        pub again: Accessor<u32> = seen.clone(),
    );
    joined
}

/// A field given an existing derived node, which held it as a source node before its binding was read.
pub fn existing(n: &SourceNode<u32>) -> Pos {
    let n: SourceNode<u32> = n.clone();
    let doubled: DerivedNode<u32> = node!(|n| *n.get() * 2);
    let pos: Pos = node!(pub x: u32 = 1, pub y: u32 = doubled);
    pos
}
