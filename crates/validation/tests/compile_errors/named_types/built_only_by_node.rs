// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Only `node!` builds a named type's views of handles: they hold their `node` and sub-nodes in a struct they deref
// to, so no struct literal, record update or pattern takes them apart or puts them together (spec §4.3).
use lithia::{SourceHandle, node};

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub size: node!(pub w: u8 = 2));
    pos
}

fn main() {
    let b: Pos = make();
    let x: SourceHandle<u32> = node!(7u32);
    let _ = Pos { node: b.node, x, size: b.size };
    let _ = Pos { x: node!(8u32), ..make() };
    let PosSetter { x: _, .. } = make().setter();
}
