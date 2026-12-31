// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph's field or output named `node`, nested ones too, where its type holds its host-node (spec §3.3,
// §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub node: u32 = 2);
    pos
}

fn till(n: &SourceHandle<u32>) -> Till {
    let till: Till = node!(|n| -> u64 (pub coins: u32, node: bool) { emit { coins: *n.get(), node: true }; 0 });
    till
}

fn rect() -> Rect {
    let rect: Rect = node!(pub w: u32 = 2, pub size: node!(pub r#node: u8 = 1));
    rect
}

fn split() -> Split {
    let split: Split = node!(pub w: u32 = 2, pub halves: |w| -> u32 (pub low: u32, pub node: u32) {
        emit { low: *w.get() / 2, node: *w.get() / 2 };
        0
    });
    split
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _ = (make(), till(&n), rect(), split());
}
