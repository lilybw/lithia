// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The crate's paths and what generic code reaches through them: a node's identity, state, error and site through
//! `Identified` and `Metadata`, a `node`'s capabilities, tasks, errors and the prelude (spec §3).

use std::sync::{Arc, Mutex};

use lithia::node::{Identified, Metadata};
use lithia::{DerivedHandle, NodeId, Site, SourceHandle, State, node};

lithia::types!();

fn id_of(item: &impl Identified) -> NodeId {
    item.id()
}

fn observed<O: Metadata>(item: &O) -> (State, bool, &'static Site) {
    (*item.state().get(), item.error().get().is_none(), item.site())
}

fn make() -> Pos {
    let pos: Pos = node!(pub x: u32 = 1, pub y: u32 = 2);
    pos
}

#[lithia::test]
async fn generic_code_reaches_the_identity_of_every_handle_view_reader_and_sub_graph() {
    let count: SourceHandle<u32> = node!(3);
    let rect = node!(w: 2u32, area: |w| *w.get() * 2);
    let pos: Pos = make();
    let ids: [NodeId; 5] = [
        id_of(&count),
        id_of(&count.accessor()),
        id_of(&count.setter()),
        id_of(&count.node.state()),
        id_of(&count.node.error()),
    ];
    assert!(ids.iter().all(|id: &NodeId| *id == count.id()), "{ids:?}");
    let host: NodeId = rect.node.id();
    assert_eq!((id_of(&rect), id_of(&rect.accessor()), id_of(&rect.setter())), (host, host, host));
    assert_eq!(id_of(&rect.setter().area), rect.area.id());
    let pos_host: NodeId = pos.node.id();
    assert_eq!((id_of(&pos), id_of(&pos.accessor()), id_of(&pos.setter())), (pos_host, pos_host, pos_host));
}

#[lithia::test]
async fn generic_code_reaches_the_state_error_and_site_of_whatever_reads() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let rect = node!(w: 2u32, area: |w| *w.get() * 2);
    let pos: Pos = make();
    lithia::flush().await;
    assert_eq!(observed(&doubled), (State::Ready, true, doubled.node.site()));
    assert_eq!(observed(&&count.accessor()), (State::Ready, true, count.node.site()));
    assert_eq!(observed(&rect), (State::Ready, true, rect.node.site()));
    assert_eq!(observed(&pos.accessor()), (State::Ready, true, pos.node.site()));
    // A reader observes the node it reads.
    assert_eq!(observed(&doubled.node.state()).2, doubled.node.site());
    // As traits, they reach a sub-graph's host-node, which keeps no such method of its own.
    assert_eq!((rect.id(), rect.site()), (rect.node.id(), rect.node.site()));
}

#[lithia::test]
async fn a_node_reflows_and_is_disposed_as_the_handle_it_holds() {
    let count: SourceHandle<u32> = node!(1);
    let runs: Arc<Mutex<u32>> = Arc::new(Mutex::new(0));
    let counted: Arc<Mutex<u32>> = runs.clone();
    let doubled: DerivedHandle<u32> = node!(|count| {
        *counted.lock().unwrap() += 1;
        *count.get() * 2
    });
    lithia::flush().await;
    lithia::reflow(&doubled.node);
    lithia::flush().await;
    assert_eq!(*runs.lock().unwrap(), 2, "a reflow of its `node` reran it");
    let rect = node!(w: 2u32, h: 3u32);
    lithia::reflow(&rect.node);
    lithia::dispose(&rect.node);
    assert_eq!(rect.node.state().get(), State::Ghost);
    lithia::dispose(&count.node);
    assert_eq!(lithia::try_reflow(&count.node), Err(lithia::error::DisposedError));
}

#[lithia::test]
async fn a_spawned_task_gives_its_output_and_a_rejected_write_its_value() {
    let count: SourceHandle<u32> = node!(3);
    let reader: SourceHandle<u32> = count.clone();
    let doubled: u32 = lithia::spawn(async move { *reader.get() * 2 }).await.unwrap();
    assert_eq!(doubled, 6);
    lithia::dispose(&count);
    let back: Result<(), u32> = count.try_set(4).map_err(lithia::error::SetError::into_inner);
    assert_eq!(back, Err(4));
}

#[tokio::test]
async fn a_scope_runs_a_future_in_place_as_a_lithia_task_whose_polls_are_batches() {
    let a: SourceHandle<u32> = node!(0);
    let b: SourceHandle<u32> = node!(0);
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::new(Mutex::new(Vec::new()));
    let log: Arc<Mutex<Vec<(u32, u32)>>> = seen.clone();
    let _pair: DerivedHandle<()> = node!(|a, b| log.lock().unwrap().push((*a.get(), *b.get())));
    lithia::flush().await;
    let total: u32 = lithia::task::scope(async {
        a.set(1);
        b.set(2);
        lithia::flush().await;
        *a.get() + *b.get()
    })
    .await;
    assert_eq!(total, 3);
    // Both writes came in one poll, so one batch: the pair never saw one without the other.
    assert_eq!(*seen.lock().unwrap(), [(0, 0), (1, 2)]);
}

#[lithia::test]
async fn every_path_of_the_crate_names_its_item() {
    let count: lithia::prelude::SourceHandle<u32> = node!(0, { disposed: lithia::options::disposed::MASK });
    let doubled: lithia::DerivedHandle<u32> =
        node!(|count| *count.get() * 2, { resilience: lithia::options::resilience::NONE, equals: lithia::options::eq });
    let _: &lithia::node::NodeOf<SourceHandle<u32>> = &count.node;
    let _: lithia::node::StateReader = doubled.node.state();
    let _: lithia::node::ErrorReader = doubled.node.error();
    let _: lithia::node::Changes<u32> = count.changes();
    let _: &lithia::node::Site = count.node.site();
    let _: lithia::graph::Unsettable<u32> = node!(w: 2u32, area: |w| *w.get() * 2).setter().area;
    let spawned: lithia::task::JoinHandle<()> = lithia::task::spawn(async {});
    let scoped: lithia::task::Task<std::future::Ready<u32>> = lithia::task::scope(std::future::ready(7));
    assert_eq!((spawned.await.is_ok(), scoped.await), (true, 7));
    let _: Option<lithia::error::JoinError> = None;
    let _: Option<lithia::error::Failure> = None;
    let _: lithia::options::disposed::Disposed = lithia::disposed::PEND;
    fn bound<T: lithia::traits::Readable + lithia::traits::Identified + lithia::traits::Metadata>(_: &T) {}
    bound(&doubled);
    lithia::flush().await;
}

mod prelude {
    use lithia::prelude::*;

    /// What the prelude alone brings: the macros, the handles, their traits, `Ref` and `State`.
    fn sum(a: &impl Readable<Value = u32>, b: &impl Metadata<Value = u32>) -> u32 {
        let read: Ref<u32> = a.get();
        if b.state().get() == State::Ready { *read + *b.get() } else { *read }
    }

    #[lithia::test]
    async fn the_prelude_is_enough_for_a_node_and_generic_code() {
        let count: SourceHandle<u32> = node!(3);
        let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
        let view: Accessor<u32> = count.accessor();
        let writer: Setter<u32> = count.setter();
        lithia::flush().await;
        assert_eq!((sum(&view, &doubled), view.id()), (9, writer.id()));
    }
}

/// A source's `NodeOf` writes through its own methods and hands a write on a ghost back, never applies it.
#[lithia::test]
async fn a_nodes_own_write_methods_refuse_a_disposed_source() {
    let counts: SourceHandle<Vec<u32>> = node!(vec![1]);
    assert!(counts.node.try_set(vec![2]).is_ok());
    assert!(counts.node.try_update(|v: &Vec<u32>| v.iter().map(|n: &u32| n + 1).collect()).is_ok());
    assert!(counts.node.try_modify(|v: &mut Vec<u32>| v.push(9)).is_ok());
    assert_eq!(*counts.get(), vec![3, 9]);
    lithia::dispose(&counts);
    let kept: Vec<u32> = counts.node.try_set(vec![7]).expect_err("a ghost").into_inner();
    assert_eq!(kept, vec![7], "the value comes back");
    assert!(counts.node.try_update(|v: &Vec<u32>| v.clone()).is_err());
    assert!(counts.node.try_modify(|v: &mut Vec<u32>| v.clear()).is_err());
    assert!(counts.try_set(vec![8]).is_err() && counts.try_modify(|v: &mut Vec<u32>| v.clear()).is_err());
}
