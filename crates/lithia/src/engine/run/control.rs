// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A run's shared state: its id, cancellation, waker, stamp and creation places (spec §7.3, §8).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Waker;

use crate::api::site::SiteAddress;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{AtomicBitsCell, NodeId, RunId, Stamp};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::WeakNodeRef;
use crate::engine::graph::scope::Scope;
use crate::engine::sync::{AtomicBool, Mutex, MutexGuard};

/// Creations so far at each site in one run: an unkeyed node's place in its lineage.
pub(super) type SiteCounts = Vec<(SiteAddress, u64)>;

crate::engine::sync::thread_local! {
    /// A reset control the last run a fast path ran here left, for the next run made on this thread.
    static SPARE: std::cell::RefCell<Option<Arc<RunControl>>> = const { std::cell::RefCell::new(None) };
}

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
        }
    }

    /// A control for a new run of the node `node` refers to, which takes `node` over: `kept`, which
    /// an ended run left, or a new one.
    pub(crate) fn for_run(kept: Option<Arc<RunControl>>, node: WeakNodeRef, header: &Header) -> Arc<RunControl> {
        // Without one, a spare this thread kept, so a run spawned by a write allocates no control.
        let kept: Option<Arc<RunControl>> = kept.or_else(|| {
            SPARE.try_with(|spare: &std::cell::RefCell<Option<Arc<RunControl>>>| spare.take()).ok().flatten()
        });
        if let Some(mut kept) = kept
            && let Some(control) = Arc::get_mut(&mut kept)
        {
            control.renew(node, header);
            return kept;
        }
        Arc::new(RunControl::new(node, Some(header.id), header.scope.clone()))
    }

    /// Keeps `kept`, a reset control no run took (`reset`), for the next run made on this thread.
    pub(crate) fn spare(kept: Option<Arc<RunControl>>) {
        if let Some(kept) = kept {
            let _ = SPARE.try_with(|spare: &std::cell::RefCell<Option<Arc<RunControl>>>| spare.replace(Some(kept)));
        }
    }

    /// Readies an ended run's control for another run, which its exclusive borrow shows nothing else
    /// can see; false, and left as it is, if the run created, suppressed or waited (spec §7.3 item 4).
    pub(crate) fn reset(&mut self) -> bool {
        // Every field is named, so a field added later does not compile until it is weighed here.
        let RunControl {
            // The next run's own, which `renew` sets.
            node: _,
            node_id: _,
            node_scope: _,
            scope,
            id,
            cancelled,
            waker,
            first_release_done,
            stamp,
            polled_at,
            creations,
            cut_suppressed_nodes,
        }: &mut RunControl = self;
        let Creations { counts, lineage }: &mut Creations = creations.get_mut();
        if lineage.is_some() || !counts.is_empty() || cut_suppressed_nodes.get().is_some() || waker.get_mut().is_some()
        {
            return false;
        }
        drop(scope.take());
        // Published to the next run's other threads by the scheduling lock its start takes.
        id.store(RunId::NONE, Ordering::Relaxed);
        cancelled.store(false, Ordering::Relaxed);
        first_release_done.store(false, Ordering::Relaxed);
        stamp.store(Stamp::NONE, Ordering::Relaxed);
        polled_at.store(Stamp::NONE, Ordering::Relaxed);
        true
    }

    /// Gives a reset control to a run of the node `node` refers to, keeping the scope it shares with
    /// the last run; the run's only reference to its node is `node`, which it takes over.
    pub(crate) fn renew(&mut self, node: WeakNodeRef, header: &Header) {
        self.node = node;
        self.node_id = Some(header.id);
        // The node's own scope, unless it is the one kept (spec §11.3).
        if !Arc::ptr_eq(&self.node_scope, &header.scope) {
            self.node_scope = header.scope.clone();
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

    pub(crate) fn id(&self) -> RunId {
        self.id.load(Ordering::Acquire)
    }

    /// Set under the node's scheduling lock before the run's first poll; a release store suffices.
    pub(crate) fn set_id(&self, id: RunId) {
        self.id.store(id, Ordering::Release);
    }

    pub(crate) fn scope(&self) -> Arc<Scope> {
        self.scope.get().unwrap_or(&self.node_scope).clone()
    }

    /// Sets the scope as the run starts; a run starts once. The node's own scope is left unset,
    /// as `scope` returns it then (spec §11.3).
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

    pub(crate) fn first_release_done(&self) -> bool {
        self.first_release_done.load(Ordering::Acquire)
    }

    pub(crate) fn set_first_release_done(&self) {
        self.first_release_done.store(true, Ordering::Release);
    }

    /// Records a change stamp produced by the node's own item.
    pub(crate) fn note_stamp(&self, stamp: Stamp) {
        self.stamp.fetch_max(stamp, Ordering::SeqCst);
    }

    /// Only the run's own task touches it, during its poll, so the store needs no ordering.
    pub(super) fn begin_poll(&self) {
        self.stamp.store(Stamp::NONE, Ordering::Relaxed);
        self.polled_at.store(crate::engine::graph::ids::now(), Ordering::Relaxed);
    }

    /// The version clock as the current poll began; only the run's own task reads it.
    pub(crate) fn polled_at(&self) -> Stamp {
        self.polled_at.load(Ordering::Relaxed)
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::fixtures::source;
    use crate::engine::graph::ids::WriterId;

    fn control(scope: &Arc<Scope>) -> RunControl {
        RunControl::new(crate::engine::graph::node::dangling(), None, scope.clone())
    }

    #[test]
    fn an_ended_runs_control_is_reset_unless_the_run_created_suppressed_or_waited() {
        let scope: Arc<Scope> = Scope::new();
        let node: crate::engine::graph::node::NodeRef = source().node.erased();
        // What a run leaves, each by itself: (name, how it leaves it) -> whether the control is reset.
        type Leave = fn(&mut RunControl, &crate::engine::graph::node::NodeRef);
        let table: [(&str, Leave, bool); 6] = [
            ("nothing", |_: &mut RunControl, _: &crate::engine::graph::node::NodeRef| {}, true),
            (
                "a lineage",
                |control: &mut RunControl, node: &crate::engine::graph::node::NodeRef| {
                    control.creations.get_mut().lineage = Some(Lineage::root(WriterId::node(node.header().id)));
                },
                false,
            ),
            (
                "a count",
                |control: &mut RunControl, _: &crate::engine::graph::node::NodeRef| {
                    control.creations.get_mut().counts.push((1, 1));
                },
                false,
            ),
            (
                "a suppressed node",
                |control: &mut RunControl, node: &crate::engine::graph::node::NodeRef| {
                    control.set_cut_suppressed(vec![node.header().id]);
                },
                false,
            ),
            (
                "a waker",
                |control: &mut RunControl, _: &crate::engine::graph::node::NodeRef| {
                    *control.waker.get_mut() = Some(Waker::noop().clone());
                },
                false,
            ),
            (
                "a run's marks",
                |control: &mut RunControl, _: &crate::engine::graph::node::NodeRef| {
                    control.id.store(RunId::FIRST, Ordering::Relaxed);
                    control.cancelled.store(true, Ordering::Relaxed);
                    control.first_release_done.store(true, Ordering::Relaxed);
                    control.stamp.store(crate::engine::graph::ids::next_stamp(), Ordering::Relaxed);
                    let _ = control.scope.set(Scope::new());
                },
                true,
            ),
        ];
        for (name, leave, resets) in table {
            let mut control: RunControl = control(&scope);
            leave(&mut control, &node);
            assert_eq!(control.reset(), resets, "{name}");
            if resets {
                assert_eq!(control.id.load(Ordering::Relaxed), RunId::NONE, "{name}");
                assert!(
                    !control.cancelled.load(Ordering::Relaxed) && !control.first_release_done.load(Ordering::Relaxed),
                    "{name}"
                );
                assert_eq!(control.stamp.load(Ordering::Relaxed), Stamp::NONE, "{name}");
                assert!(control.scope.get().is_none(), "{name}");
            }
        }
    }

    #[test]
    fn a_renewed_control_takes_its_nodes_scope_and_a_spare_is_taken_by_the_next_run() {
        let node: crate::engine::graph::node::NodeRef = source().node.erased();
        let header: &Header = node.header();
        let mut control: RunControl = control(&Scope::new());
        control.renew(Arc::downgrade(&node), header);
        assert!(Arc::ptr_eq(&control.node_scope, &header.scope), "the node's own scope");
        assert_eq!(control.node_id, Some(header.id));
        // A control kept is the one the next run takes, renewed; one something else holds is not taken over.
        let marked: Stamp = crate::engine::graph::ids::next_stamp();
        control.stamp.store(marked, Ordering::Relaxed);
        RunControl::spare(Some(Arc::new(control)));
        let next: Arc<RunControl> = RunControl::for_run(None, Arc::downgrade(&node), header);
        assert_eq!(next.stamp.load(Ordering::Relaxed), marked, "the spare");
    }
}
