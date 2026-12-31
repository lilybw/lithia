// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Batches: the writes, creations, reflows and deferrals made between two batch boundaries, recorded in the
//! current frame's batch or delivered at once (spec §6.2).

use std::cell::RefCell;
use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::{HandlePart, NodeHandle};
use crate::engine::context::{self, Frame, ThreadContext};
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scope::{self, ScopeToken};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::handles::{add_outside, drop_outside};
use crate::engine::protocol::first_poll::HeldWindows;
#[cfg(feature = "test-util")]
use crate::engine::run::control::RunControl;

/// A function deferred until a propagation window settles.
pub(crate) struct Deferred {
    pub(crate) f: Box<dyn FnOnce() + Send>,
    /// Held until the function has run, or until it is dropped unrun.
    pub(crate) token: ScopeToken,
    pub(crate) runtime: Option<tokio::runtime::Handle>,
}

/// Nodes a batch wrote, each with the stamp it took and the sub-nodes it changed; one is held inline, so
/// a write from outside lithia, a batch of its own, allocates nothing for it.
pub(crate) type Changed = smallvec::SmallVec<[(WeakNodeRef, NodeId, Stamp, SubNodesChanged); 1]>;

/// Writes, node creations, reflows and deferrals made between two batch boundaries.
#[derive(Default)]
pub(crate) struct Batch {
    /// Written source nodes, the stamp each write took and the sub-nodes it changed.
    pub(crate) writes: Changed,
    /// Reflow targets and the stamp each reflow took.
    pub(crate) reflows: Vec<(WeakNodeRef, NodeId, Stamp)>,
    /// New derived and async source nodes.
    pub(crate) creations: Vec<WeakNodeRef>,
    /// Reclaimed keyed nodes whose captures changed, which rerun.
    pub(crate) refreshes: Vec<WeakNodeRef>,
    /// Nodes reached again that owe a run, and the stamp each took as it was.
    pub(crate) owed_runs: Vec<(WeakNodeRef, NodeId, Stamp)>,
    /// Nodes that lost a parent, and the newest change of it that each reads: it reruns none that ran on that.
    pub(crate) lost_parents: Vec<(WeakNodeRef, NodeId, Stamp)>,
    pub(crate) defers: Vec<Deferred>,
    /// The nodes written, reflowed and refreshed above.
    pub(crate) kept: Kept,
    /// Windows that waited for the first polls of loads it dropped, let go of once the writes above are delivered.
    pub(crate) held: HeldWindows,
}

/// A node that a batch changes, held as by a handle until the batch is delivered: its last one may go before
/// (spec §6.2).
pub(crate) struct KeptForDelivery(NodeHandle);

/// Two are held inline, as `SubNodesChanged` lists two inline.
type Kept = smallvec::SmallVec<[KeptForDelivery; 2]>;

impl KeptForDelivery {
    /// Holds `node`, or its output at `output_index`. Not while the batch is borrowed: a node reached again may owe a run.
    fn new(node: &NodeRef, output_index: Option<u32>) -> KeptForDelivery {
        let handle: NodeHandle = NodeHandle { node: node.clone(), output_index, part: HandlePart::Value };
        add_outside(&handle, 1);
        KeptForDelivery(handle)
    }
}

impl Drop for KeptForDelivery {
    fn drop(&mut self) {
        drop_outside(&self.0);
    }
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.writes.is_empty()
            && self.reflows.is_empty()
            && self.creations.is_empty()
            && self.refreshes.is_empty()
            && self.owed_runs.is_empty()
            && self.lost_parents.is_empty()
            && self.defers.is_empty()
            && self.held.is_empty()
    }

    /// Adds what `more` holds.
    pub(crate) fn append(&mut self, more: Batch) {
        let Batch { writes, reflows, creations, refreshes, owed_runs, lost_parents, defers, kept, held }: Batch = more;
        self.writes.extend(writes);
        self.reflows.extend(reflows);
        self.creations.extend(creations);
        self.refreshes.extend(refreshes);
        self.owed_runs.extend(owed_runs);
        self.lost_parents.extend(lost_parents);
        self.defers.extend(defers);
        self.kept.extend(kept);
        self.held.append(held);
    }
}

crate::engine::sync::thread_local! {
    static CLOSURE_CREATIONS: RefCell<Vec<WeakNodeRef>> = const { RefCell::new(Vec::new()) };
}

/// Delivers node creations made inside a closure, and runs the drops it gathered, once the write lock is released.
pub(crate) struct ClosureCreations(());

impl ClosureCreations {
    pub(crate) fn new() -> ClosureCreations {
        ClosureCreations(())
    }
}

impl Drop for ClosureCreations {
    fn drop(&mut self) {
        if context::closure_depth() != 0 {
            return;
        }
        // The drops the closure gathered (spec §10.3).
        crate::engine::lifetime::drops::run_gathered();
        let creations: Vec<WeakNodeRef> = CLOSURE_CREATIONS
            .try_with(|list: &RefCell<Vec<WeakNodeRef>>| std::mem::take(&mut *list.borrow_mut()))
            .unwrap_or_default();
        if !creations.is_empty() {
            let batch: Batch = Batch { creations, ..Batch::default() };
            crate::engine::protocol::deliver::deliver_outside(batch, &scope::foreign_task_scope());
        }
    }
}

/// Records a change to a source node, and the sub-nodes it changed, in the current batch, or delivers it at once.
pub(crate) fn record_write(node: &NodeRef, stamp: Stamp, sub_nodes: SubNodesChanged) {
    let written = |sub_node: &SubNode| KeptForDelivery::new(node, node.output_of(*sub_node));
    let kept: Kept = sub_nodes.listed().iter().map(written).collect();
    let write: (WeakNodeRef, NodeId, Stamp, SubNodesChanged) =
        (Arc::downgrade(node), node.identity().id, stamp, sub_nodes);
    let detached: Option<Batch> = context::with_here(|here: ThreadContext<'_>| {
        #[cfg(feature = "test-util")]
        note_written(here, node);
        record_in(here.frame, |batch: &mut Batch| {
            batch.writes.push(write);
            batch.kept.extend(kept);
        })
    });
    deliver_detached(detached);
}

/// Adds what `batch` holds to the current batch, or delivers it at once.
pub(crate) fn record_batch(batch: Batch) {
    let mut more: Option<Batch> = Some(batch);
    record(|batch: &mut Batch| batch.append(more.take().unwrap_or_default()));
}

/// Records windows that loads dropped here held, in the current batch, or lets go of them at once with what took the
/// loads' place.
pub(crate) fn record_held_windows(held: HeldWindows) {
    if held.is_empty() {
        return;
    }
    let left: Option<HeldWindows> = context::with_frame(move |frame: Option<&Frame>| match frame {
        Some(frame) => {
            frame.batch_mut().held.append(held);
            None
        }
        None => Some(held),
    });
    if let Some(held) = left {
        held.bring_what_took_its_place(None).close();
    }
}

/// Notes, on the running node, a node it writes without an edge, so `lithia::testing::settled`
/// follows the write (spec §11.3).
#[cfg(feature = "test-util")]
fn note_written(here: ThreadContext<'_>, node: &NodeRef) {
    let Some(writer) = here.run().and_then(|run: &Arc<RunControl>| run.node.upgrade()) else {
        return;
    };
    let target: *const () = Arc::as_ptr(node).cast::<()>();
    let edge: bool = std::ptr::eq(Arc::as_ptr(&writer).cast::<()>(), target)
        || writer.write_targets().iter().any(|weak: &WeakNodeRef| std::ptr::eq(weak.as_ptr().cast::<()>(), target));
    if edge {
        return;
    }
    crate::testing::trace::note_wrote(&mut writer.scheduling().lock().trace, node);
}

/// Records a reclaimed keyed node that reruns on new captures (spec §10.1, Keyed nodes).
pub(crate) fn record_refresh(node: &NodeRef) {
    let (weak, kept): (WeakNodeRef, KeptForDelivery) = (Arc::downgrade(node), KeptForDelivery::new(node, None));
    record(move |batch: &mut Batch| {
        batch.refreshes.push(weak);
        batch.kept.push(kept);
    });
}

/// Records the run a node reached again at `stamp` owes (spec §7.2, Creator order).
pub(crate) fn record_owed_run(node: &NodeRef, stamp: Stamp) {
    let owed: (WeakNodeRef, NodeId, Stamp) = (Arc::downgrade(node), node.identity().id, stamp);
    record(move |batch: &mut Batch| batch.owed_runs.push(owed));
}

/// Records the disposal of a parent of each of `children`, with the newest change of it that each reads (spec §10.5).
pub(crate) fn record_lost_parents(children: &[(NodeRef, Stamp)]) {
    if children.is_empty() {
        return;
    }
    let lost: Vec<(WeakNodeRef, NodeId, Stamp)> = children
        .iter()
        .map(|(child, newest): &(NodeRef, Stamp)| (Arc::downgrade(child), child.identity().id, *newest))
        .collect();
    record(move |batch: &mut Batch| batch.lost_parents.extend(lost));
}

/// Records a reflow in the current batch, or delivers it at once.
pub(crate) fn record_reflow(node: &NodeRef, stamp: Stamp) {
    let kept: KeptForDelivery = KeptForDelivery::new(node, None);
    let detached: Option<Batch> = context::with_here(|here: ThreadContext<'_>| {
        #[cfg(feature = "test-util")]
        note_written(here, node);
        record_in(here.frame, |batch: &mut Batch| {
            batch.reflows.push((Arc::downgrade(node), node.identity().id, stamp));
            batch.kept.push(kept);
        })
    });
    deliver_detached(detached);
}

/// Records a new derived or async source node, which gets its first run at delivery.
pub(crate) fn record_creation(node: &NodeRef) {
    let weak: WeakNodeRef = Arc::downgrade(node);
    let detached: Option<Batch> = context::with_here(move |here: ThreadContext<'_>| {
        if here.frame.is_none() && here.closure_depth > 0 {
            CLOSURE_CREATIONS.with(|list: &RefCell<Vec<WeakNodeRef>>| list.borrow_mut().push(weak));
            return None;
        }
        record_in(here.frame, move |batch: &mut Batch| batch.creations.push(weak))
    });
    deliver_detached(detached);
}

/// Records a deferred function in the current batch, or attaches it to the latest propagation window.
pub(crate) fn record_defer(deferred: Deferred) {
    let pending: Option<Deferred> = context::with_frame(move |frame: Option<&Frame>| match frame {
        Some(frame) => {
            frame.batch_mut().defers.push(deferred);
            None
        }
        None => Some(deferred),
    });
    if let Some(deferred) = pending {
        let window: Option<Arc<PropagationWindow>> = deferred.token.scope().last();
        match window {
            Some(window) => crate::engine::protocol::defer::attach_defers(vec![window], vec![deferred]),
            None => crate::engine::protocol::defer::fire_deferred(deferred),
        }
    }
}

fn record(push: impl FnOnce(&mut Batch)) {
    let detached: Option<Batch> = context::with_frame(move |frame: Option<&Frame>| record_in(frame, push));
    deliver_detached(detached);
}

/// Pushes into `frame`'s batch, or into a batch of its own, returned for delivery, when there is no frame.
fn record_in(frame: Option<&Frame>, push: impl FnOnce(&mut Batch)) -> Option<Batch> {
    match frame {
        Some(frame) => {
            push(&mut frame.batch_mut());
            None
        }
        None => {
            let mut batch: Batch = Batch::default();
            push(&mut batch);
            Some(batch)
        }
    }
}

/// Delivers a batch recorded with no frame, as an outside batch of this task's or thread's scope.
fn deliver_detached(detached: Option<Batch>) {
    if let Some(batch) = detached {
        crate::engine::protocol::deliver::deliver_outside(batch, &scope::foreign_task_scope());
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::options::{Options, Policies};
    use crate::engine::context::ClosureGuard;
    use crate::engine::fixtures::{SITE, source};
    use crate::expand::capture::Captured;
    use crate::expand::create::{derived, node_handle_of};
    use crate::expand::options::DefaultComparator;

    #[test]
    fn a_node_made_in_a_closure_outside_every_task_gets_its_seed_once_the_closure_ends() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let _enter: tokio::runtime::EnterGuard<'_> = runtime.enter();
        let input: crate::api::handle::SourceHandle<u32> = source();
        let creations: ClosureCreations = ClosureCreations::new();
        let closure: ClosureGuard = ClosureGuard::enter();
        let reader = derived(
            &SITE,
            &[node_handle_of(&input)],
            &Captured::default(),
            0,
            || 0,
            Options::new(Policies::new()),
            |_: DefaultComparator<u32>| None,
        );
        let node: NodeRef = reader.node.erased();
        assert!(node.scheduling().lock().creation_undelivered, "its creation waits for the closure to end");
        drop(closure);
        drop(creations);
        assert!(!node.scheduling().lock().creation_undelivered, "seeded once the closure ended");
    }
}
