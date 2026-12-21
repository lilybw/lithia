// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// `Identified` is sealed like the other handle traits: only lithia's types implement it (spec §3, §3.3).
use lithia::traits::Identified;
use lithia::{NodeId, SourceNode, node};

struct Labelled(SourceNode<u32>);

impl Identified for Labelled {
    fn __lithia_node_id(&self) -> NodeId {
        self.0.id()
    }
}

fn main() {
    let count: SourceNode<u32> = node!(0);
    let _labelled: Labelled = Labelled(count);
}
