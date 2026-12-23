// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The standard traits on lithia's types: identities, conversions, operators, fused streams and sites as
//! keys (spec §3.3, §3.4, §3.6, §5.1).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use futures_core::stream::FusedStream;
use lithia::{Accessor, Changes, DerivedHandle, NodeId, Ref, Setter, Site, SourceHandle, State, Unsettable, node};

#[lithia::test]
async fn every_handle_and_view_of_a_node_shares_its_id() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let ids: [NodeId; 4] = [count.id(), count.clone().id(), count.accessor().id(), count.setter().id()];
    assert!(ids.iter().all(|id: &NodeId| *id == count.id()));
    assert_eq!(doubled.accessor().id(), doubled.id());
    // A node's id is larger than its parents' (spec §5.1), and displays as its number.
    assert!(doubled.id() > count.id());
    assert_eq!(count.id().to_string().parse::<u64>().map(|_: u64| ()), Ok(()));
    let seen: HashSet<NodeId> = [count.id(), doubled.id(), count.accessor().id()].into();
    assert_eq!(seen.len(), 2);
}

#[lithia::test]
async fn each_output_has_an_id_of_its_own_and_a_sub_graph_its_host_nodes() {
    let count: SourceHandle<u32> = node!(3);
    let split = node!(|count| (low, high) {
        emit { low: *count.get() % 10, high: *count.get() / 10 };
    });
    let rect = node!(w: 2u32, area: |w| *w.get() * 2);
    let ids: HashSet<NodeId> = [split.node.id(), split.low.id(), split.high.id()].into();
    assert_eq!(ids.len(), 3);
    assert_eq!(split.node.id(), split.node.handle().id());
    assert_eq!(split.low.accessor().id(), split.low.id());
    // A handle's `Debug` names the id `id()` gives.
    assert!(format!("{:?}", split.high).contains(&format!("{:?}", split.high.id())));
    assert_eq!((rect.accessor().node.id(), rect.setter().node.id()), (rect.node.id(), rect.node.id()));
    // An `Unsettable` holds no handle, but names the node it stands for.
    let area: Unsettable<u32> = rect.setter().area;
    assert_eq!((area.id(), rect.setter().w.id()), (rect.area.id(), rect.w.id()));
    assert_ne!(area.id(), rect.w.id());
}

#[lithia::test]
async fn views_convert_from_the_handles_that_grant_them() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let reader: Accessor<u32> = Accessor::from(&count);
    let writer: Setter<u32> = (&count).into();
    let derived_reader: Accessor<u32> = doubled.clone().into();
    writer.set(5);
    lithia::flush().await;
    assert_eq!((*reader.get(), *derived_reader.get()), (5, 10));
    assert_eq!((reader.id(), writer.id(), derived_reader.id()), (count.id(), count.id(), doubled.id()));
    // By value, the view outlives the handle it came from, as `node!(0).accessor()` does.
    let owned: Setter<u32> = Setter::from(count.clone());
    let read_owned: Accessor<u32> = Accessor::from(count);
    owned.set(6);
    assert_eq!(*read_owned.get(), 6);
}

#[lithia::test]
async fn a_read_computes_iterates_and_converts_as_its_value() {
    let count: SourceHandle<u32> = node!(6);
    let step: SourceHandle<u32> = node!(4);
    let flag: SourceHandle<bool> = node!(true);
    let rows: SourceHandle<Vec<u32>> = node!(vec![1, 2, 3]);
    let shift: SourceHandle<i64> = node!(-3);
    assert_eq!(count.get() + 1, 7);
    assert_eq!(count.get() - step.get(), 2);
    assert_eq!(count.get() * &step.get(), 24);
    assert_eq!(&count.get() / 4, 1);
    assert_eq!(&count.get() % step.get(), 2);
    assert_eq!((count.get() & 3, count.get() | 1, count.get() ^ step.get()), (2, 7, 2));
    assert_eq!((count.get() << 2, count.get() >> 1), (24, 3));
    assert_eq!((-shift.get(), !flag.get(), !&count.get()), (3, false, !6u32));
    let mut total: u32 = 0;
    for row in &rows.get() {
        total += row;
    }
    assert_eq!(total, (&rows.get()).into_iter().sum::<u32>());
    // A `Ref` built from a value is held as a read of it is: equal words are `ptr_eq`, an `Arc` is shared.
    assert!(Ref::ptr_eq(&Ref::from(6u32), &count.get()));
    let shared: Arc<String> = Arc::new("ada".to_string());
    let read: Ref<String> = Ref::from(Arc::clone(&shared));
    assert!(Ref::ptr_eq(&read, &read.clone()) && Arc::strong_count(&shared) == 2);
    let built: Ref<String> = "ada".to_string().into();
    assert!(built == read && !Ref::ptr_eq(&built, &read));
}

#[lithia::test]
async fn a_stream_is_terminated_once_it_has_ended() {
    let count: SourceHandle<u32> = node!(3);
    let mut stream: Changes<u32> = count.changes();
    assert!(!stream.is_terminated());
    assert_eq!(stream.next().await.as_deref(), Some(&3));
    lithia::dispose(&count);
    assert_eq!(stream.next().await, None);
    assert!(stream.is_terminated());
    assert_eq!(stream.next().await, None);
}

/// A node that fails once `n` is set above zero, for its `Failure`'s site.
fn failing(n: &SourceHandle<u32>) -> DerivedHandle<u32> {
    node!(|n| {
        assert!(*n.get() == 0, "failed on purpose");
        0
    })
}

fn failure_site(node: &DerivedHandle<u32>) -> Site {
    assert_eq!(node.node.state().get(), State::Failed);
    match &*node.node.error().get() {
        Some(failure) => failure.site,
        None => panic!("a failed node holds its failure"),
    }
}

#[lithia::test]
async fn sites_compare_and_hash_by_where_their_calls_are() {
    let n: SourceHandle<u32> = node!(0);
    let (first, second): (DerivedHandle<u32>, DerivedHandle<u32>) = (failing(&n), failing(&n));
    let elsewhere: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() == 0, "failed on purpose");
        0
    });
    n.set(1);
    lithia::flush().await;
    let mut failures: HashMap<Site, u32> = HashMap::new();
    for node in [&first, &second, &elsewhere] {
        *failures.entry(failure_site(node)).or_default() += 1;
    }
    assert_eq!(failure_site(&first), failure_site(&second));
    assert_ne!(failure_site(&first), failure_site(&elsewhere));
    assert_eq!((failures[&failure_site(&first)], failures[&failure_site(&elsewhere)]), (2, 1));
}
