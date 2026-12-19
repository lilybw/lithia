// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Every handle's reserved sub-node `node`: the node itself, its site and its own value, a host-node's for a
//! sub-graph (spec §3.3, §3.7).

use lithia::{Accessor, DerivedNode, Site, SourceNode, node};

#[lithia::test]
async fn a_handles_node_reads_and_writes_the_nodes_own_value() {
    let count: SourceNode<u32> = node!(3);
    let doubled: DerivedNode<u32> = node!(|count| *count.get() * 2);
    let reader: Accessor<u32> = count.accessor();
    lithia::flush().await;
    assert_eq!((*count.node.get(), *doubled.node.get(), *reader.node.get()), (3, 6, 3));
    // A write through `node` is the handle's own write: the child reruns for it.
    count.node.set(5);
    lithia::flush().await;
    assert_eq!((*count.get(), *doubled.node.get(), *reader.node.get()), (5, 10, 5));
}

#[lithia::test]
async fn a_nodes_site_is_where_its_call_stands_and_an_outputs_its_host_nodes() {
    let line: u32 = line!() + 1;
    let count: SourceNode<u32> = node!(3);
    let site: &'static Site = count.node.site();
    assert_eq!((site.file, site.line), (file!(), line));
    // Every handle of one node gives one site, a static of its call.
    assert!(std::ptr::eq(site, count.accessor().node.site()));
    let split = node!(|count| (low, high) {
        emit { low: *count.get() % 10, high: *count.get() / 10 };
    });
    assert!(std::ptr::eq(split.low.node.site(), split.node.site()));
    assert!(std::ptr::eq(split.high.node.site(), split.host().node.site()));
    assert!(!std::ptr::eq(split.node.site(), site));
}

#[lithia::test]
async fn a_sub_graphs_node_is_its_host_node() {
    let count: SourceNode<u32> = node!(4);
    let derived = node!(|count| (twice) {
        emit { twice: *count.get() * 2 };
        *count.get() + 1
    });
    let source = node!((a: u32) {
        emit { a: 1 };
        7u8
    });
    let rect = node!(w: 2u32, h: 3u32);
    lithia::flush().await;
    assert_eq!((*derived.node.get(), *derived.twice.get(), *source.node.get()), (5, 8, 7));
    assert_eq!(*rect.node.get(), ());
    // A source host-node's `node` writes its own value alone, as the sub-graph's `set` does.
    source.node.set(9);
    assert_eq!((*source.get(), *source.a.get()), (9, 1));
    // The views read and write it as their host-node's handle does.
    assert_eq!(*source.accessor().node.get(), 9);
    source.setter().node.set(10);
    assert_eq!(*source.node.get(), 10);
    assert_eq!(rect.node.site().path, rect.path());
}
