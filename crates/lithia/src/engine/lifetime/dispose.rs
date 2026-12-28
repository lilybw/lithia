// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Manual disposal and ghosts (spec §10.4, §10.5).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::state::Failure;
use crate::engine::context;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{ChangeSender, NodeRef};
use crate::engine::graph::outputs::AnyOutput;
use crate::engine::graph::parts::Edge;
use crate::engine::graph::scheduling::{LetGo, RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::engine::lifetime::last_item::{self, LastItem, LostParents};
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support;
use crate::engine::lifetime::support::edges::RecountedReaders;
use crate::engine::lifetime::teardown::detach;
use crate::engine::protocol;
use crate::engine::protocol::batch;
use crate::engine::run::load;
use crate::engine::sync::MutexGuard;

/// The error of an output that fails with its disposed host-node (spec §10.5).
const HOST_DISPOSED: &str = "host disposed";

/// Stops the node `host`, or its output at `output` alone, for good. It is neither an item nor a change: no child reruns
/// for it, and each still runs on the last change before it (spec §10.4).
#[track_caller]
pub(crate) fn dispose(host: &NodeRef, output: Option<u32>) {
    context::assert_not_in_closure("lithia::dispose");
    let _op: Operation = op::enter();
    let item: Arc<LastItem> = LastItem::of(host, output);
    let mut children: Children = Children::new();
    let closed: Closed = loop {
        match close(host, output, &item, &children) {
            Closing::Closed(closed) => break closed,
            Closing::Read(readers) => {
                for reader in readers {
                    let expects: bool = last_item::expect(&reader, &item);
                    children.insert(reader.identity().id, (reader, expects));
                }
            }
            Closing::Ghost => {
                for (reader, _) in children.values().filter(|(_, expects): &&(NodeRef, bool)| *expects) {
                    last_item::expect_no_more(reader, &item);
                }
                return;
            }
        }
    };
    let Closed { lost_by, reached, recounted, outputs, kept, dropped } = closed;
    for readers in recounted {
        readers.settle();
    }
    for node in reached {
        support::counts::settle_later(node, true);
    }
    let mut lost: Vec<(NodeRef, Stamp)> = Vec::new();
    for (id, (reader, expects)) in children {
        match lost_by.get(&id) {
            Some(newest) => {
                last_item::lost(&reader, expects.then_some(&item), *newest);
                support::counts::settle_later(reader.clone(), true);
                lost.push((reader, *newest));
            }
            // Freed, or let go of the node, before it closed.
            None if expects => last_item::expect_no_more(&reader, &item),
            None => {}
        }
    }
    if let Some(kept) = kept {
        kept.release(host);
    }
    dropped.wake();
    match output {
        None => {
            // A ghost supports nothing: its targets, creations and the children of its own value lose its edges.
            support::counts::settle_later(host.clone(), false);
            host.wake_state_streams();
            teardown(host);
        }
        Some(index) => {
            let output: &Arc<dyn AnyOutput> = &host.outputs()[index as usize];
            output.visible_state().drop_every_load().wake();
            // Its state's streams give the ghost's state before they end (spec §3.4).
            output.visible_state().stamps.wake();
            output.end_streams();
        }
    }
    let (stamp, failed): (Stamp, SubNodesChanged) = outputs;
    if stamp.is_some() {
        batch::record_write(host, stamp, failed);
    }
    batch::record_lost_parents(&lost);
}

/// The children of what is disposed of, and whether each keeps its last item.
type Children = BTreeMap<NodeId, (NodeRef, bool)>;

/// How an attempt to close a node or output went.
enum Closing {
    /// It was a ghost already.
    Ghost,
    /// These read it, and were not known yet: they are to expect its last item before it closes.
    Read(Vec<NodeRef>),
    Closed(Closed),
}

/// What is left to do for a node or output that closed, once the locks it closed under are released.
struct Closed {
    /// The children that lost it, each with the newest change of what it read.
    lost_by: BTreeMap<NodeId, Stamp>,
    /// Nodes it wrote, which it supports no more.
    reached: Vec<NodeRef>,
    /// The readers of its living outputs.
    recounted: Vec<RecountedReaders>,
    /// The stamp and the states of its outputs that failed or recovered with it.
    outputs: (Stamp, SubNodesChanged),
    /// What it kept for the parents it lost itself.
    kept: Option<Box<LostParents>>,
    dropped: DroppedLoads,
}

/// Makes `host`, or its output at `output`, a ghost, under its write and scheduling locks: no write or emit lands in it
/// afterwards, and it supports none of its readers, all of which must be among `known`. `item` is its last from here on.
fn close(host: &NodeRef, output: Option<u32>, item: &LastItem, known: &Children) -> Closing {
    let visible: &VisibleState = host.visible_state_of(output);
    let _write: MutexGuard<'_, ()> = host.scheduling().write_lock.lock();
    let mut guard: SchedulingLockGuard<'_> = host.scheduling().lock();
    let sched: &mut SchedulingState = &mut guard;
    if visible.is_ghost() {
        return Closing::Ghost;
    }
    let readers: Vec<NodeRef> = sched.readers_where(|sub_node: SubNode| host.output_of(sub_node) == output);
    let is_new = |reader: &NodeRef| !known.contains_key(&reader.identity().id);
    if readers.iter().any(is_new) {
        return Closing::Read(readers.into_iter().filter(is_new).collect());
    }
    // Before the counts change: a trial that read the edges and not yet the counts walks again.
    sched.lose_edges();
    let mut lost_by: BTreeMap<NodeId, Stamp> = BTreeMap::new();
    for reader in &readers {
        support::edges::parent_edge_lost(reader.lifetime(), host.as_node(), output);
        // Before the ghost's state is stabilized: that is no change to run on.
        lost_by.entry(reader.identity().id).or_insert_with(|| {
            let is_of_it = |edge: &Edge| host.output_of(edge.sub_node) == output;
            last_item::newest_change_among(reader.as_node(), host, is_of_it)
        });
    }
    item.close();
    visible.transition(phase::GHOST, phase::PENDING);
    let mut closed: Closed = Closed {
        lost_by,
        reached: Vec::new(),
        recounted: Vec::new(),
        outputs: (Stamp::NONE, SubNodesChanged::none()),
        kept: None,
        dropped: DroppedLoads::default(),
    };
    // With the lock still held: a child linked later finds it closed, and what it shows as a ghost.
    match output {
        Some(index) => {
            let _: Stamp = visible.stabilize(host.outputs()[index as usize].disposed().0);
        }
        None => close_host(host, sched, &mut closed),
    }
    Closing::Closed(closed)
}

/// The rest of closing a whole node: its living outputs go on without it, those whose `resilience` says so failed.
fn close_host(host: &NodeRef, sched: &mut SchedulingState, closed: &mut Closed) {
    let fails: bool = host.identity().shape.ghost_fails();
    let failure: Option<Arc<Failure>> = fails.then(|| Arc::new(Failure::new(HOST_DISPOSED, *host.identity().site)));
    closed.dropped.append(host.outputs_follow_the_disposal(failure.as_ref()));
    let mut failed: SubNodesChanged = SubNodesChanged::none();
    for (index, output) in (0u32..).zip(host.outputs()) {
        if !output.visible_state().is_ghost() && output.fails_with_the_host() {
            failed = failed.with(SubNode::state_of(Some(index))).with(SubNode::error_of(Some(index)));
        }
    }
    let _: Stamp = host.visible_state().stabilize(host.identity().shape.disposed.0);
    closed.outputs = (host.stabilize(), failed);
    support::edges::stop_writing(host.as_node(), sched, &mut closed.reached);
    // Beside `crossed_zero`'s: a handle that comes or goes meanwhile sees the ghost, or its count is seen here. Before
    // the node's own flags fall, so a reader of an output that is held never goes without support.
    crate::engine::sync::fence(Ordering::SeqCst);
    for index in 0..host.outputs().len() as u32 {
        closed.recounted.push(support::edges::recount_output(host, sched, index));
    }
    closed.kept = sched.run_state_mut().and_then(|runs: &mut RunSchedule| runs.lost_parents.take());
}

/// Lets go of all that a run of the ghost `node` would need, and of what its body made. Its value stays for the children
/// still to run on it, and goes as its `disposed` option says.
fn teardown(node: &NodeRef) {
    protocol::lifecycle::retire(node);
    let mut generation: Vec<NodeRef> = Vec::new();
    {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        let let_go: LetGo = sched.close(&mut generation);
        support::edges::creations_lost(&generation, let_go);
    }
    let me: Option<NodeRef> = node.lifetime().support.lock().take();
    if me.is_some() {
        crate::engine::diag::support_released(node.identity().site);
    }
    let sender: Option<ChangeSender> = node.visible_state().changes.lock().take();
    drop(sender);
    // Its state's and error's streams end too, after the ghost's state (spec §3.4).
    let sender: Option<ChangeSender> = node.visible_state().stamps.watchers.lock().take();
    drop(sender);
    node.release_code();
    load::start_without_a_run(node, node.take_unstarted_loads());
    node.visible_state().drop_every_load().wake();
    detach(node.as_node()).release(generation);
    drop(me);
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::api::options::{Options, Policies};
    use crate::engine::fixtures::SITE;
    use crate::engine::lifetime::support::trial::Trial;
    use crate::expand::hosts::source_host;
    use crate::expand::options::DefaultComparator;
    use crate::expand::outputs::{OutputDecl, OutputIndex, output_decl};

    #[test]
    fn disposing_an_output_tells_the_trial_that_claimed_its_host_node() {
        let out: OutputIndex<u32> = OutputIndex::new(0);
        let own: Options<u32> = Options::new(Policies::new());
        let output: OutputDecl = output_decl(&SITE, out, Some(0), own, |_: DefaultComparator<u32>| None);
        let host: SourceHandle<()> = source_host(&SITE, (), Options::new(Policies::new()), vec![output]);
        let erased: NodeRef = host.node.erased();
        let trial: Arc<Trial> = Trial::fresh();
        erased.scheduling().lock().claim = Some(trial.clone());
        dispose(&erased, Some(0));
        erased.scheduling().lock().claim = None;
        assert!(trial.is_dirty(), "the trial may have counted the edges of the output's readers");
    }
}
