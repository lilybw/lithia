// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's scheduling state and its lock: entries, the run slot, the propagation windows it owes (spec §7, §11.4).

pub(crate) mod entries;
pub(crate) mod run_slot;
pub(crate) mod subscribers;
#[cfg(test)]
mod tests;
pub(crate) mod waves;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::exec::fast_path::SlowRunHint;
use crate::engine::graph::ids::{AtomicBitsCell, NodeId, RunId, Stamp};
use crate::engine::graph::keyed::{self, Key, KeyedSet};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::load::Load;
use crate::engine::graph::node::{AnyNode, NodeRef, Readers, WeakNodeRef};
use crate::engine::graph::propagation_window::PropagationWindows;
use crate::engine::graph::scheduling::entries::{OpenEntriesByPropagationWindow, OpenEntry, RunReason};
use crate::engine::graph::scheduling::run_slot::{FirstPollsDue, RunSlot, ServedList, ServedPropagationWindow};
use crate::engine::graph::scheduling::subscribers::Subscribers;
use crate::engine::graph::scheduling::waves::UnframedWaves;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::last_item::{self, LostParents};
use crate::engine::sync::{Mutex, MutexGuard};

/// What a node is scheduled by: its scheduling lock and state, its current run and the lock its writers take.
pub(crate) struct Scheduling {
    /// Id of the current run; stale items are discarded. A run start moves it, but an async source's block has its run's
    /// id from when it is brought: there only `BlockAndComparator::replace` moves it, with the block.
    pub(crate) current_run: AtomicBitsCell<RunId>,
    /// Its scheduling lock (spec §11.4 step 1).
    pub(crate) state: Mutex<SchedulingState>,
    /// Serializes writers; never poisons.
    pub(crate) write_lock: Mutex<()>,
    /// Whether its last run timed on the fast path was slow; read for a node whose body is synchronous alone.
    pub(crate) last_run_was_slow: SlowRunHint,
}

impl Scheduling {
    /// A new node's, with a run state if it has a body, its run id `run`.
    #[inline]
    pub(crate) fn new(has_body: bool, run: RunId) -> Scheduling {
        Scheduling {
            current_run: AtomicBitsCell::new(run),
            state: Mutex::new(SchedulingState::new(has_body)),
            write_lock: Mutex::new(()),
            last_run_was_slow: SlowRunHint::default(),
        }
    }

    /// Takes the node's scheduling lock (spec §11.4, step 1).
    pub(crate) fn lock(&self) -> SchedulingLockGuard<'_> {
        SchedulingLockGuard(self.state.lock())
    }

    /// The live edges to the node's sub-nodes that a change of `changed` reaches, pruning freed children (spec §7.6).
    pub(crate) fn readers(&self, changed: &SubNodesChanged) -> Readers {
        let readers: Readers = self.lock().readers(changed);
        readers
    }

    /// Removes a freed or disposed child from the subscriber list; whether it was the last one.
    pub(crate) fn unsubscribe(&self, child: NodeId) -> bool {
        let mut guard: SchedulingLockGuard<'_> = self.lock();
        guard.subscribers.remove(child) && guard.subscribers.is_empty()
    }
}

/// Scheduler state of one node, guarded by its scheduling lock (spec §7, §11.4).
pub(crate) struct SchedulingState {
    /// A run task was spawned and has not started yet.
    pub(crate) queued: bool,
    /// Created, but its creation has not been delivered yet.
    pub(crate) creation_undelivered: bool,
    /// Children by id, held weakly; a freed child removes itself, without a scan of the others.
    pub(crate) subscribers: Subscribers,
    /// What `lithia::testing::settled` follows from this node; only `testing::trace` touches it.
    pub(crate) trace: crate::testing::trace::Trace,
    /// The cut reruns it owes, which `lithia::testing::settled` waits for.
    pub(crate) cut_reruns_owed: crate::testing::cut_reruns::CutRerunsOwed,
    /// The run tasks that hold it, which `lithia::testing::settled` waits for.
    #[cfg_attr(not(any(feature = "test-util", lithia_loom, test)), allow(dead_code))]
    pub(crate) run_tasks_holding: crate::testing::run_tasks::RunTasksHolding,
    /// What its runs created and hold, made at its first creation or cut (spec §7.4, §10.1).
    pub(crate) creations: Option<Box<CreatorState>>,
    /// Disposed: creations under this node get no creator.
    pub(crate) disposed: bool,
    /// A stopped run's generation is being released; the node is not quiet until it is.
    pub(crate) releasing: bool,
    /// On a chain root: no node below has two parents or `batches: WHOLE`, so a write may go
    /// unframed (spec §7.2, Framing).
    pub(crate) unframed_writes_allowed: bool,
    /// On a chain root: writes delivered unframed whose propagation windows may still be under way, made by the first.
    pub(crate) waves: Option<Box<UnframedWaves>>,
    /// Its writer edges count on its targets: set once it registered as their writer.
    pub(crate) registered: bool,
    /// When the time of a node marked to end with its next emission is over, once a task of its work has begun it; all of
    /// them keep to it (spec §10.1).
    pub(crate) last_emission_due_by: Option<Box<tokio::time::Instant>>,
    /// Its run state, for a node with a body, made with the node.
    pub(crate) run_state: Option<Box<RunSchedule>>,
}

/// The run state of a node with a body: its open entries, the run in flight and the propagation windows it owes (spec
/// §7, §11.4).
pub(crate) struct RunSchedule {
    /// Open entries not taken by a run, one per propagation window the node is framed in.
    pub(crate) entries: OpenEntriesByPropagationWindow,
    /// The run in flight, if any.
    pub(crate) run_in_flight: Option<RunSlot>,
    /// Propagation windows a superseded run served, handed to the next run.
    pub(crate) handover: ServedList,
    /// The first polls of loads yet to end, and the propagation windows that wait for those alone; made for the first.
    pub(crate) first_polls_due: Option<Box<FirstPollsDue>>,
    /// Clock stamp when the run behind the node's values started; none while no run stands behind them: before the
    /// first, once it declined one, or once a parent's failure kept one off that the stamps don't tell of (spec §9.2).
    pub(crate) ran_at: Stamp,
    /// It declined a run as nothing reached it, and owes that run once something does again (spec §7.2, Creator order).
    pub(crate) owes_a_run: bool,
    /// What it keeps for the parents it lost, disposed of or constant; made for the first, and there for good, so that the
    /// node is looked at each time it may have come to rest (spec §10.5).
    pub(crate) lost_parents: Option<Box<LostParents>>,
    /// Run starts in the current window, for the rerun-rate warning (spec §12).
    pub(crate) rate: crate::engine::diag::RateWindow,
}

impl RunSchedule {
    pub(crate) fn new() -> RunSchedule {
        RunSchedule {
            entries: OpenEntriesByPropagationWindow::default(),
            run_in_flight: None,
            handover: ServedList::new(),
            first_polls_due: None,
            ran_at: Stamp::NONE,
            owes_a_run: false,
            lost_parents: None,
            rate: crate::engine::diag::RateWindow::new(),
        }
    }
}

/// What a creator's runs created and hold, and the propagation windows a cut derived writer's next run leaves alone
/// (spec §7.4, §10.1).
#[derive(Default)]
pub(crate) struct CreatorState {
    /// The generation: nodes the runs created without a key, held until the next run is decided.
    pub(crate) generation: Vec<NodeRef>,
    /// The generation's keyed nodes; a release hands them to the holdover.
    pub(crate) keyed_nodes: KeyedSet,
    /// Keyed nodes of released generations, held until a run ends without being superseded.
    pub(crate) holdover: KeyedSet,
    /// The lineage a top-level node's creations descend from, made at its first creation.
    pub(crate) root_lineage: Option<Arc<Lineage>>,
    /// Nodes this node created that wait for it to decide them before they run.
    pub(crate) awaiting_creator_decision: Vec<(NodeId, WeakNodeRef)>,
    /// Propagation windows whose writes by a derived node's lineage its cut rerun leaves alone, taken by the next run to
    /// start: a block keeps its own (spec §7.4).
    pub(crate) cut_rerun_windows: PropagationWindows,
}

/// A node's scheduling lock, held; lithia's tests and `test-util` builds, in debug, check its invariants (spec §11.4)
/// as it is released. `let guard: SchedulingLockGuard<'_> = node.scheduling().lock();`
pub(crate) struct SchedulingLockGuard<'a>(MutexGuard<'a, SchedulingState>);

impl std::ops::Deref for SchedulingLockGuard<'_> {
    type Target = SchedulingState;

    fn deref(&self) -> &SchedulingState {
        &self.0
    }
}

impl std::ops::DerefMut for SchedulingLockGuard<'_> {
    fn deref_mut(&mut self) -> &mut SchedulingState {
        &mut self.0
    }
}

impl Drop for SchedulingLockGuard<'_> {
    fn drop(&mut self) {
        #[cfg(all(debug_assertions, any(test, feature = "test-util")))]
        if !std::thread::panicking() {
            self.0.check();
        }
    }
}

impl SchedulingState {
    /// A node's scheduling state, with a run state if it has a body: its creation is then undelivered, and it is seeded
    /// once that is delivered (spec §11.4 step 7).
    pub(crate) fn new(has_body: bool) -> SchedulingState {
        SchedulingState {
            queued: false,
            creation_undelivered: has_body,
            subscribers: Subscribers::new(),
            trace: crate::testing::trace::Trace::new(),
            cut_reruns_owed: crate::testing::cut_reruns::CutRerunsOwed::new(),
            run_tasks_holding: crate::testing::run_tasks::RunTasksHolding::new(),
            creations: None,
            disposed: false,
            releasing: false,
            unframed_writes_allowed: true,
            waves: None,
            registered: false,
            last_emission_due_by: None,
            run_state: has_body.then(|| Box::new(RunSchedule::new())),
        }
    }
}

impl SchedulingState {
    /// Panics unless the invariants of what the lock guards hold, each of which its assertion names.
    #[cfg(all(debug_assertions, any(test, feature = "test-util")))]
    fn check(&self) {
        let Some(runs) = self.run_state() else {
            return;
        };
        use crate::engine::graph::ids::PropagationWindowId;
        let mut previous: Option<PropagationWindowId> = None;
        for (id, entry) in runs.entries.iter() {
            assert!(
                previous.is_none_or(|before: PropagationWindowId| before < *id),
                "lithia: entries out of propagation window order"
            );
            assert_eq!(*id, entry.window.id, "lithia: an entry filed under another propagation window");
            assert!(
                !entry.due.contains(RunReason::RUNNABLE) || entry.owed_releases.is_empty(),
                "lithia: a runnable entry still waits on a parent"
            );
            previous = Some(*id);
        }
        let served: &[ServedPropagationWindow] =
            runs.run_in_flight.as_ref().map_or(&[], |slot: &RunSlot| slot.served.as_slice());
        let waiting: &[ServedPropagationWindow] =
            runs.first_polls_due.as_deref().map_or(&[], |due: &FirstPollsDue| due.served.as_slice());
        for list in [served, runs.handover.as_slice(), waiting] {
            assert!(
                list.is_sorted_by(|a: &ServedPropagationWindow, b: &ServedPropagationWindow| a.window.id < b.window.id),
                "lithia: served propagation windows out of window order"
            );
            for record in list {
                assert!(record.released || record.tokens > 0, "lithia: an unreleased obligation holds no token");
            }
        }
        assert!(
            runs.first_poll_is_due() || waiting.is_empty(),
            "lithia: a propagation window waits for a first poll that has ended"
        );
        assert!(runs.run_in_flight.is_none() || runs.handover.is_empty(), "lithia: a handover beside a run in flight");
        assert!(
            runs.run_in_flight
                .as_ref()
                .is_none_or(|slot: &RunSlot| slot.waiting_input.is_empty() || !slot.owes_a_release()),
            "lithia: input settled while it waited for a run that has not released"
        );
    }

    /// A node's scheduling state with a run part, as a derived node's, on its own.
    #[cfg(test)]
    pub(crate) fn with_run_state() -> Box<SchedulingState> {
        Box::new(SchedulingState { creation_undelivered: false, ..SchedulingState::new(true) })
    }

    /// Its run state, for a node with a body.
    #[inline]
    pub(crate) fn run_state(&self) -> Option<&RunSchedule> {
        self.run_state.as_deref()
    }

    /// Its run state, for a node with a body, to change.
    #[inline]
    pub(crate) fn run_state_mut(&mut self) -> Option<&mut RunSchedule> {
        self.run_state.as_deref_mut()
    }

    /// Its run state, where only a node with a body can be: framed, seeded or running (`write.rs`, `deliver.rs`).
    #[inline]
    #[track_caller]
    pub(crate) fn body_run_state(&mut self) -> &mut RunSchedule {
        match self.run_state.as_deref_mut() {
            Some(runs) => runs,
            None => unreachable!("lithia: a node without a body has no run state"),
        }
    }

    /// The run in flight, if any.
    #[inline]
    pub(crate) fn run_slot(&self) -> Option<&RunSlot> {
        self.run_state()?.run_in_flight.as_ref()
    }

    /// Propagation windows a superseded run served, handed to the next run.
    #[inline]
    pub(crate) fn handover(&self) -> &[ServedPropagationWindow] {
        self.run_state().map_or(&[], |runs: &RunSchedule| runs.handover.as_slice())
    }

    /// Whether any entry is open.
    #[cfg(any(feature = "test-util", lithia_loom, test))]
    #[inline]
    pub(crate) fn has_entries(&self) -> bool {
        self.run_state().is_some_and(|runs: &RunSchedule| !runs.entries.is_empty())
    }

    /// What its runs created and hold, made at the first use.
    pub(crate) fn creations_mut(&mut self) -> &mut CreatorState {
        self.creations.get_or_insert_with(Box::default)
    }

    /// Whether this node, as `child`'s creator, may still replace it or keep it: an entry it has not
    /// decided, a run it will start or restart, or a run under way that has not reclaimed `child`.
    pub(crate) fn decides(&self, child: &dyn AnyNode) -> bool {
        let (undecided_entry, next_run, restart): (bool, bool, bool) = match self.run_state() {
            Some(runs) => (
                runs.entries.values().any(|entry: &OpenEntry| !entry.due.contains(RunReason::RUNNABLE)),
                runs.run_in_flight.is_none()
                    && (self.queued
                        || !runs.handover.is_empty()
                        || runs.entries.values().any(|entry: &OpenEntry| entry.due.contains(RunReason::RUNNABLE))),
                runs.run_in_flight.as_ref().is_some_and(|slot: &RunSlot| slot.restart),
            ),
            None => (false, self.queued, false),
        };
        undecided_entry || next_run || restart || child.lifetime().is_undecided()
    }

    /// Releases the generation: unkeyed nodes into `out`, keyed ones into the holdover; the unkeyed ones are let go of.
    pub(crate) fn take_generation(&mut self, out: &mut Vec<NodeRef>) {
        // Most runs create nothing: no member to mark undecided, nothing to move (spec §10.1).
        let Some(creations) = self.creations.as_deref_mut() else {
            return;
        };
        // Undecided until the release lands: a run of theirs must not start in between.
        for node in &creations.generation {
            node.lifetime().set_undecided(true);
        }
        out.append(&mut creations.generation);
        let keyed: KeyedSet = std::mem::take(&mut creations.keyed_nodes);
        for node in keyed.iter() {
            node.lifetime().set_undecided(true);
        }
        creations.holdover.merge(keyed);
    }

    /// Releases everything the node's runs hold into `out`: its generation and keyed nodes left behind, and the holdover,
    /// which its last run did not take over, replaced.
    pub(crate) fn release_all(&mut self, out: &mut Vec<NodeRef>) {
        let from: usize = out.len();
        if let Some(creations) = self.creations.as_deref_mut() {
            out.append(&mut creations.generation);
            creations.keyed_nodes.drain_into(out);
            out[from..].iter().for_each(crate::engine::lifetime::support::edges::leave_behind);
            creations.holdover.drain_into(out);
        }
    }

    /// Every node the node's runs hold.
    pub(crate) fn creations(&self) -> impl Iterator<Item = &NodeRef> {
        self.creations.as_deref().into_iter().flat_map(|creations: &CreatorState| {
            creations.generation.iter().chain(creations.keyed_nodes.iter()).chain(creations.holdover.iter())
        })
    }

    /// Lets go of the holdover's keyed nodes into `out`.
    pub(crate) fn drain_holdover(&mut self, out: &mut Vec<NodeRef>) {
        if let Some(creations) = self.creations.as_deref_mut() {
            creations.holdover.drain_into(out);
        }
    }

    /// Removes one held node, wherever it is held, and lets go of it.
    pub(crate) fn remove_creation(&mut self, id: NodeId) -> Option<NodeRef> {
        let creations: &mut CreatorState = self.creations.as_deref_mut()?;
        match creations.generation.iter().position(|member: &NodeRef| member.identity().id == id) {
            Some(at) => Some(creations.generation.swap_remove(at)),
            None => creations.keyed_nodes.remove(id).or_else(|| creations.holdover.remove(id)),
        }
    }

    /// Whether any run work is pending or in flight.
    #[cfg_attr(not(any(feature = "test-util", lithia_loom, test)), allow(dead_code))]
    pub(crate) fn busy(&self) -> bool {
        self.run_slot().is_some()
            || self.queued
            || !self.handover().is_empty()
            || self.releasing
            || self.run_state().is_some_and(RunSchedule::first_poll_is_due)
    }

    /// Whether `node`, whose state this is, is at work: a run of it is under way, queued or owed, or it awaits a load, so it
    /// may still emit (spec §10.1).
    pub(crate) fn is_at_work(&self, node: &dyn AnyNode) -> bool {
        self.run_slot().is_some()
            || self.next_run_is_due(node)
            || last_item::awaits_a_loss(self)
            || self.run_state().is_some_and(RunSchedule::first_poll_is_due)
            || self.awaits_a_load(node, None)
    }

    /// Whether a run of `node`, whose state this is, after the one in flight, if any, is queued or owed.
    pub(crate) fn next_run_is_due(&self, node: &dyn AnyNode) -> bool {
        let runs = |runs: &RunSchedule| {
            !runs.handover.is_empty()
                || !runs.entries.is_empty()
                || runs.owes_a_run
                || runs.run_in_flight.as_ref().is_some_and(RunSlot::has_a_successor_due)
        };
        self.queued
            || self.creation_undelivered
            || self.run_state().is_some_and(runs)
            || last_item::owes_a_last_item(node, self)
    }

    /// Whether `node`, whose state this is, awaits a load besides `landing`.
    pub(crate) fn awaits_a_load(&self, node: &dyn AnyNode, landing: Option<&Arc<Load>>) -> bool {
        node.every_visible_state().any(|visible: &VisibleState| visible.awaits_a_load(landing))
            || node.lifetime().loads_landing.load(Ordering::SeqCst) > u32::from(landing.is_some())
    }

    /// No run work pending or in flight, no first run or cut rerun still to seed, no entry open, and no run task that
    /// holds the node.
    #[cfg(any(feature = "test-util", lithia_loom, test))]
    pub(crate) fn is_quiet(&self) -> bool {
        !(self.busy()
            || self.creation_undelivered
            || self.cut_reruns_owed.any()
            || self.has_entries()
            || self.run_tasks_holding.any())
    }

    /// Closes the node to new children, releasing its generation into `out`.
    pub(crate) fn close(&mut self, out: &mut Vec<NodeRef>) {
        self.disposed = true;
        self.release_all(out);
    }

    /// Records a node created by this node's run in its generation, or, keyed, in its keyed set, if it is `held` there;
    /// returns the keyed nodes created before whose key hashes alike, to check for a duplicate.
    pub(crate) fn note_created(&mut self, node: &NodeRef, key: Option<&Key>, held: bool) -> Vec<NodeRef> {
        crate::testing::trace::note_created(&mut self.trace, node);
        if !held {
            return Vec::new();
        }
        if let Some(key) = key {
            keyed::note_fresh(self, key.hash, node)
        } else {
            self.creations_mut().generation.push(node.clone());
            Vec::new()
        }
    }
}
