// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A run's shared state: its id, cancellation, waker, stamp and creation places (spec §7.3, §8).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Waker;

use crate::api::site::SiteAddress;
use crate::engine::graph::awaited::LatestWrite;
use crate::engine::graph::identity::Identity;
use crate::engine::graph::ids::{AtomicBitsCell, NodeId, RunId, Stamp};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::WeakNodeRef;
use crate::engine::graph::scope::Scope;
use crate::engine::sync::{AtomicBool, Mutex, MutexGuard};

/// Creations so far at each site in one run: an unkeyed node's place in its lineage.
pub(super) type SiteCounts = Vec<(SiteAddress, u64)>;

/// What a run's creations share: their places so far, and the lineage they descend from.
#[derive(Default)]
pub(super) struct Creations {
    counts: SiteCounts,
    /// The creator's lineage, fetched at the run's first creation.
    lineage: Option<Arc<Lineage>>,
}

/// State of one run shared between its task and the scheduler.
pub(crate) struct RunControl {
    pub(crate) node: WeakNodeRef,
    /// The node's id; none once a run is made for a node already freed.
    pub(crate) node_id: Option<NodeId>,
    /// The scope of the propagation windows the run serves, set once as it starts unless it is the node's; unset, the
    /// node's.
    #[allow(clippy::disallowed_types)] // set under the scheduling lock before the body first polls
    pub(super) scope: std::sync::OnceLock<Arc<Scope>>,
    pub(super) node_scope: Arc<Scope>,
    pub(super) id: AtomicBitsCell<RunId>,
    pub(super) cancelled: AtomicBool,
    pub(super) waker: Mutex<Option<Waker>>,
    pub(super) first_release_done: AtomicBool,
    /// Newest change stamp of the node's own items during the current poll.
    pub(super) stamp: AtomicBitsCell<Stamp>,
    /// The version clock as the current poll began: the node's own items of the poll changed after it.
    pub(super) polled_at: AtomicBitsCell<Stamp>,
    /// Creations so far at each site, by site address: an unkeyed node's place in its lineage.
    pub(super) creations: Mutex<Creations>,
    /// Nodes this run's writes and reflows leave alone: a cut writer's rerun (spec §7.4). Set under
    /// the node's scheduling lock before the body first polls, so loom need not see it.
    #[allow(clippy::disallowed_types)]
    pub(super) cut_suppressed_nodes: std::sync::OnceLock<Vec<NodeId>>,
    /// The run's latest write of its node's own value, and what that still awaits (spec §3.6).
    pub(super) own_value: LatestWrite,
}

impl RunControl {
    #[allow(clippy::disallowed_types)]
    pub(crate) fn new(node: WeakNodeRef, node_id: Option<NodeId>, scope: Arc<Scope>) -> RunControl {
        RunControl {
            node,
            node_id,
            scope: std::sync::OnceLock::new(),
            node_scope: scope,
            id: AtomicBitsCell::new(RunId::NONE),
            cancelled: AtomicBool::new(false),
            waker: Mutex::new(None),
            first_release_done: AtomicBool::new(false),
            stamp: AtomicBitsCell::new(Stamp::NONE),
            polled_at: AtomicBitsCell::new(Stamp::NONE),
            creations: Mutex::new(Creations::default()),
            cut_suppressed_nodes: std::sync::OnceLock::new(),
            own_value: LatestWrite::default(),
        }
    }

    /// A control for a new run of the node `node` refers to, of identity `identity`, which takes `node` over; made in
    /// the allocation of `ended`, the control of a run that has ended, if nothing else refers to that one.
    #[inline]
    pub(crate) fn for_run(node: WeakNodeRef, identity: &Identity, ended: Option<Arc<RunControl>>) -> Arc<RunControl> {
        let control: RunControl = RunControl::new(node, Some(identity.id), identity.scope.clone());
        match ended {
            Some(mut ended) => match Arc::get_mut(&mut ended) {
                Some(unshared) => {
                    *unshared = control;
                    ended
                }
                None => Arc::new(control),
            },
            None => Arc::new(control),
        }
    }

    /// Sets, once, the nodes this run leaves alone.
    pub(crate) fn set_cut_suppressed(&self, nodes: Vec<NodeId>) {
        let _ = self.cut_suppressed_nodes.set(nodes);
    }

    /// Whether this run leaves writes to `node` alone.
    pub(crate) fn leaves_alone(&self, node: NodeId) -> bool {
        self.cut_suppressed_nodes.get().is_some_and(|nodes: &Vec<NodeId>| nodes.contains(&node))
    }

    /// The lineage this run's creations descend from, and for an unkeyed one its place among the
    /// run's creations at `site`; `root` gives the lineage at the run's first creation.
    pub(crate) fn creation(
        &self,
        site: SiteAddress,
        keyed: bool,
        root: impl FnOnce() -> Arc<Lineage>,
    ) -> (Arc<Lineage>, u64) {
        let mut guard: MutexGuard<'_, Creations> = self.creations.lock();
        let lineage: Arc<Lineage> = match &guard.lineage {
            Some(lineage) => lineage.clone(),
            None => {
                // Fetched without this lock held, as it takes the creator's scheduling lock.
                drop(guard);
                let lineage: Arc<Lineage> = root();
                guard = self.creations.lock();
                guard.lineage.get_or_insert(lineage).clone()
            }
        };
        if keyed {
            return (lineage, 0);
        }
        let place: u64 = match guard.counts.iter_mut().find(|(known, _): &&mut (SiteAddress, u64)| *known == site) {
            Some((_, count)) => {
                *count += 1;
                *count - 1
            }
            None => {
                guard.counts.push((site, 1));
                0
            }
        };
        (lineage, place)
    }

    #[inline]
    pub(crate) fn id(&self) -> RunId {
        self.id.load(Ordering::Acquire)
    }

    /// Set under the node's scheduling lock before the run's first poll; a release store suffices.
    #[inline]
    pub(crate) fn set_id(&self, id: RunId) {
        self.id.store(id, Ordering::Release);
    }

    pub(crate) fn scope(&self) -> Arc<Scope> {
        self.scope.get().unwrap_or(&self.node_scope).clone()
    }

    /// Sets the scope as the run starts; a run starts once. The node's own scope is left unset,
    /// as `scope` returns it then (spec §11.3).
    #[inline]
    pub(crate) fn set_scope(&self, scope: &Arc<Scope>) {
        if Arc::ptr_eq(scope, &self.node_scope) {
            return;
        }
        let set: Result<(), Arc<Scope>> = self.scope.set(scope.clone());
        debug_assert!(set.is_ok(), "lithia: a run's scope was set twice");
    }

    /// Marks the run superseded or killed; its items are discarded from now on.
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether the node's own value was awaited last, and failed to arrive.
    pub(crate) fn awaited_own_value_failed(&self) -> bool {
        self.own_value.failure().is_some()
    }

    #[inline]
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Wakes the run's task so it stops at its next poll boundary.
    pub(crate) fn wake(&self) {
        let waker: Option<Waker> = self.waker.lock().clone();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(super) fn set_waker(&self, waker: &Waker) {
        let mut slot: MutexGuard<'_, Option<Waker>> = self.waker.lock();
        match slot.as_ref() {
            Some(existing) if existing.will_wake(waker) => {}
            _ => *slot = Some(waker.clone()),
        }
    }

    #[inline]
    pub(crate) fn first_release_done(&self) -> bool {
        self.first_release_done.load(Ordering::Acquire)
    }

    #[inline]
    pub(crate) fn set_first_release_done(&self) {
        self.first_release_done.store(true, Ordering::Release);
    }

    /// Records a change stamp produced by the node's own item.
    #[inline]
    pub(crate) fn note_stamp(&self, stamp: Stamp) {
        self.stamp.fetch_max(stamp, Ordering::SeqCst);
    }

    /// Only the run's own task touches it, during its poll, so the store needs no ordering.
    #[inline]
    pub(super) fn begin_poll(&self) {
        self.stamp.store(Stamp::NONE, Ordering::Relaxed);
        self.polled_at.store(crate::engine::graph::ids::now(), Ordering::Relaxed);
    }

    /// The version clock as the current poll began; only the run's own task reads it.
    #[inline]
    pub(crate) fn polled_at(&self) -> Stamp {
        self.polled_at.load(Ordering::Relaxed)
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::engine::fixtures::source;
    use crate::engine::graph::node::NodeRef;

    #[test]
    fn a_runs_control_is_made_in_an_ended_ones_allocation_only_if_nothing_else_refers_to_that_one() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let weak = || -> WeakNodeRef { Arc::downgrade(&erased) };
        let first: Arc<RunControl> = RunControl::for_run(weak(), erased.identity(), None);
        first.cancel();
        let at: *const RunControl = Arc::as_ptr(&first);
        // Nothing else refers to it: the next run's is made there, anew, so no flag of the ended run comes with it.
        let second: Arc<RunControl> = RunControl::for_run(weak(), erased.identity(), Some(first));
        assert!(std::ptr::eq(Arc::as_ptr(&second), at) && !second.is_cancelled());
        // Something still refers to it, as a step about to wake it does: it stays as it is, and the next is another.
        second.cancel();
        let held: Arc<RunControl> = second.clone();
        let third: Arc<RunControl> = RunControl::for_run(weak(), erased.identity(), Some(second));
        assert!(!std::ptr::eq(Arc::as_ptr(&third), at) && !third.is_cancelled());
        assert!(held.is_cancelled(), "a control something refers to is never made anew");
        // A weak reference to it is one too: the control it would reach is not replaced under it.
        let weakly: std::sync::Weak<RunControl> = Arc::downgrade(&third);
        let fourth: Arc<RunControl> = RunControl::for_run(weak(), erased.identity(), Some(third));
        assert!(weakly.upgrade().is_none() && !fourth.is_cancelled());
    }
}
