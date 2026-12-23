// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named type keeps nothing about its host-node beside its `node`, which each view of handles holds, so a getter
// of its trait named like one is not hidden: `pos.name()` is the sub-node `name` (spec §3.3, §3.7, §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub name: u32 = 2);
    pos
}

fn main() {
    let pos: Pos = make();
    let _ = (pos.get(), pos.accessor().get());
    pos.set(());
    let _: &SourceHandle<u32> = pos.name();
    let _ = (pos.id(), pos.path());
    let set: PosSetter = pos.setter();
    set.set(());
    let _ = set.id();
}
