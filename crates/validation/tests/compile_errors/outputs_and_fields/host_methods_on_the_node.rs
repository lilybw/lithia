// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A sub-graph keeps nothing about its host-node beside its `node`: the host-node's value, writes, identity, handle
// and site are its `node`'s, and the sub-graph's own names are its sub-nodes' (spec §3.7, §4.6).
use lithia::node;

fn main() {
    let rect = node!(w: 2u32, h: 3u32);
    let _ = rect.get();
    rect.set(());
    let _ = (rect.id(), rect.host(), rect.site(), rect.subtle_names());
}
