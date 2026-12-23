// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named sub-graph spells every sub-node's type that nothing else says, so its struct can be written; one
// left out is an error at the sub-node, a nested sub-graph's too, showing the typed spelling (spec §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let pos: Pos = node!(x: u32 = 1, y: |x| *x.get() + 1);
    let split: Split = node!(|n| (low: u32, high) {
        emit { low: *n.get(), high: 2 };
    });
    let rect: Rect = node!(size: node!(w: 2u32, h: |w| *w.get() + 1));
    let _ = (pos, split, rect);
}
