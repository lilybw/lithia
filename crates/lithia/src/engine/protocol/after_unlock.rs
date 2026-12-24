// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A step's gathered work, carried out once its locks are released (spec §11.4, step 1).

use std::sync::Arc;

use crate::Site;
use crate::engine::diag::DiagnosticAfterUnlock;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{NodeId, PropagationWindowId, Stamp};
use crate::engine::graph::node::{NodeRef, Readers};
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindowTokens};
use crate::engine::graph::scheduling::entries::{OpenEntriesByPropagationWindow, OpenEntry};
use crate::engine::graph::scheduling::run_slot::{RunSlot, ServedPropagationWindow};
use crate::engine::graph::scheduling::{LetGo, RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sets::WriterSet;
use crate::engine::protocol::propagate::{Carry, CutRerun, release_children, rerun_cut};
use crate::engine::run::control::RunControl;
use crate::testing::progress;

/// Runs to wake once a step's locks are released.
pub(super) type Wakes = Vec<Arc<RunControl>>;

/// Runs a step readies; most ready one, held inline, so they allocate nothing.
pub(crate) type Spawns = smallvec::SmallVec<[NodeRef; 1]>;

/// A parent telling its waiting children that it settled a propagation window.
pub(crate) struct Release {
    /// The parent, held until the release is carried out, whose sub-nodes' stamps each edge takes (spec §7.6, §10.1).
    pub(super) from: NodeRef,
    /// The edges to the parent's sub-nodes when the release was gathered: those its obligation counted.
    pub(super) readers: Readers,
    /// The propagation window released; the entries a counted release reaches hold it.
    pub(super) window: PropagationWindowId,
    /// Change stamp to compare against each child's last run, or 0.
    pub(super) carry: Stamp,
    /// The release brings the changes after it, up to `carry` (spec §7.6).
    pub(super) since: Stamp,
    pub(super) writers: WriterSet,
    pub(super) origin: Option<&'static Site>,
    /// `None` if the children were counted for it; else its propagation window, held, as an uncounted release
    /// opens the entries a change needs there (spec §7.2, Releasing).
    pub(super) uncounted: Option<Arc<PropagationWindow>>,
}

impl Release {
    /// A run's record released as it stands, bringing the changes after `since`; `address_releases` fills in the edges.
    pub(super) fn unaddressed(from: &NodeRef, record: &ServedPropagationWindow, since: Stamp) -> Release {
        Release {
            from: from.clone(),
            readers: Readers::new(),
            window: record.window.id,
            carry: record.carry,
            since,
            writers: record.writers.clone(),
            origin: None,
            uncounted: (!record.children_counted).then(|| record.window.clone()),
        }
    }
}

/// Folds an unreleased record into its propagation window's open entry, whose close releases it, or else releases it
/// now, bringing the changes after `since`; true if released, for `address_releases` to count.
pub(super) fn release_or_fold(
    entries: &mut OpenEntriesByPropagationWindow,
    from: &NodeRef,
    record: &ServedPropagationWindow,
    since: Stamp,
    work: &mut AfterUnlock,
) -> bool {
    match entries.get_mut(&record.window.id) {
        Some(entry) => {
            entry.carry = entry.carry.max(record.carry);
            entry.writers.union(&record.writers);
            entry.children_counted |= record.children_counted;
            false
        }
        None => {
            work.release(Release::unaddressed(from, record, since));
            true
        }
    }
}

impl RunSlot {
    /// Marks the run in flight to restart and cancels it; the caller wakes it unless it is polling.
    pub(super) fn supersede(&mut self, site: &'static Site, work: &mut AfterUnlock) {
        self.restart = true;
        self.control.cancel();
        work.diags.push(DiagnosticAfterUnlock::Superseded { site, run: self.id });
    }
}

/// Actions gathered under locks and carried out after unlocking.
pub(crate) struct AfterUnlock {
    pub(super) releases: Vec<Release>,
    pub(super) spawns: Spawns,
    pub(super) wakes: Wakes,
    pub(super) closes: PropagationWindowTokens,
    pub(super) diags: Vec<DiagnosticAfterUnlock>,
    /// Strong references taken from weak lists, dropped only after every lock is released.
    pub(super) drop_after_unlock: Vec<NodeRef>,
    /// Generations released by this step, let go of before its spawns.
    pub(super) released: Vec<NodeRef>,
    /// Created nodes their creator gated, to start again once it has moved on.
    pub(super) resumes: Vec<crate::engine::graph::node::WeakNodeRef>,
    /// Writers cut in a propagation window, to rerun once it has settled.
    pub(super) cut_reruns: Vec<CutRerun>,
    /// Stamp records whose state or error a stabilization changed, to wake their streams (spec §11.4, step 1).
    pub(super) stabilized: Vec<Arc<crate::engine::graph::sub_nodes::SubNodeStamps>>,
}

crate::engine::sync::thread_local! {
    /// An empty release buffer kept for this thread's next step, so most steps allocate none.
    static SPARE: std::cell::Cell<Vec<Release>> = const { std::cell::Cell::new(Vec::new()) };
}

/// Largest release buffer kept for reuse.
const SPARE_LIMIT: usize = 16;

fn spare_releases() -> Vec<Release> {
    SPARE.try_with(std::cell::Cell::take).unwrap_or_default()
}

fn keep_spare(mut releases: Vec<Release>) {
    if releases.capacity() > 0 && releases.capacity() <= SPARE_LIMIT {
        releases.clear();
        let _ = SPARE.try_with(|spare: &std::cell::Cell<Vec<Release>>| spare.set(releases));
    }
}

impl Default for AfterUnlock {
    fn default() -> AfterUnlock {
        AfterUnlock {
            releases: Vec::new(),
            spawns: Spawns::new(),
            wakes: Vec::new(),
            closes: PropagationWindowTokens::new(),
            diags: Vec::new(),
            drop_after_unlock: Vec::new(),
            released: Vec::new(),
            resumes: Vec::new(),
            cut_reruns: Vec::new(),
            stabilized: Vec::new(),
        }
    }
}

impl AfterUnlock {
    /// Queues a release, in this thread's spare buffer if the step has none yet.
    pub(super) fn release(&mut self, release: Release) {
        if self.releases.capacity() == 0 {
            self.releases = spare_releases();
        }
        self.releases.push(release);
    }

    /// Wakes the streams of `header`'s node's state and error once the step's locks are released, if `stabilized`,
    /// its stabilization's stamp, says it changed them.
    pub(super) fn stabilized(&mut self, header: &Header, stabilized: Stamp) {
        if stabilized.is_some() {
            self.stabilized.push(header.stamps.clone());
        }
    }

    /// Takes `sched`'s generation, let go of after the step's locks are released; what it lets go of takes back its
    /// creation edges now, under `sched`'s lock (H1 of `Lifetimes.tla`).
    pub(super) fn take_generation(&mut self, sched: &mut SchedulingState) {
        let let_go: LetGo = sched.take_generation(&mut self.released);
        crate::engine::lifetime::support::edges::creations_lost(&self.released, let_go);
    }

    /// Lets go of `sched`'s holdover after the step's locks are released, as `take_generation` does its generation.
    pub(super) fn drain_holdover(&mut self, sched: &mut SchedulingState) {
        let let_go: LetGo = sched.drain_holdover(&mut self.released);
        crate::engine::lifetime::support::edges::creations_lost(&self.released, let_go);
    }

    /// Holds `node` until the step's other references go, unless dropping it frees nothing.
    pub(super) fn drop_after_unlock(&mut self, node: NodeRef) {
        if Arc::strong_count(&node) == 1 {
            self.drop_after_unlock.push(node);
        }
    }

    /// Whether no part holds anything or has a buffer, so that forgetting it frees nothing.
    fn allocates_nothing(&self) -> bool {
        // Every part is named, so a part added later does not compile until it is weighed here.
        let AfterUnlock {
            releases,
            spawns,
            wakes,
            closes,
            diags,
            drop_after_unlock,
            released,
            resumes,
            cut_reruns,
            stabilized,
        }: &AfterUnlock = self;
        releases.capacity() == 0
            // Held inline, a run readied would be forgotten with it, as tokens would.
            && spawns.is_empty()
            && !spawns.spilled()
            && wakes.capacity() == 0
            && closes.owns_nothing()
            && diags.capacity() == 0
            && drop_after_unlock.capacity() == 0
            && released.capacity() == 0
            && resumes.capacity() == 0
            && cut_reruns.capacity() == 0
            && stabilized.capacity() == 0
    }

    fn is_drained(&self) -> bool {
        let AfterUnlock {
            releases,
            spawns,
            wakes,
            closes,
            diags,
            drop_after_unlock,
            released,
            resumes,
            cut_reruns,
            stabilized,
        }: &AfterUnlock = self;
        releases.is_empty()
            && spawns.is_empty()
            && wakes.is_empty()
            && closes.is_empty()
            && diags.is_empty()
            && drop_after_unlock.is_empty()
            && released.is_empty()
            && resumes.is_empty()
            && cut_reruns.is_empty()
            && stabilized.is_empty()
    }
}

impl Drop for AfterUnlock {
    /// Carries out what it still holds, so a panic through a step cannot leave a scope unsettled.
    fn drop(&mut self) {
        if self.is_drained() {
            if self.releases.capacity() > 0 {
                keep_spare(std::mem::take(&mut self.releases));
            }
            return;
        }
        debug_assert!(std::thread::panicking(), "lithia: protocol work dropped undrained");
        drain(std::mem::take(self));
    }
}

/// Carries out gathered work: releases, spawns and wakes, then token closes.
pub(crate) fn drain(work: AfterUnlock) {
    drain_returning_tokens(work).close();
}

/// Like `drain`, but hands the token closes back to the caller.
pub(crate) fn drain_returning_tokens(mut work: AfterUnlock) -> PropagationWindowTokens {
    // Most steps leave most parts empty; each runs only if it holds something, in the order below
    // (spec §11.4, step 1), so an empty step costs a few tests.
    if !work.releases.is_empty() {
        // In the order gathered: the releases a batch adds form the next batch.
        let mut batch: Vec<Release> = Vec::new();
        while !work.releases.is_empty() {
            std::mem::swap(&mut batch, &mut work.releases);
            for Release { from, readers, window, carry, since, writers, origin, uncounted } in batch.drain(..) {
                let carry: Carry<'_> = Carry { stamp: carry, since, uncounted: uncounted.as_ref() };
                release_children(from.header(), readers, window, carry, &writers, origin, &mut work);
                work.drop_after_unlock(from);
            }
        }
        keep_spare(batch);
    }
    if !work.diags.is_empty() {
        for diag in std::mem::take(&mut work.diags) {
            diag.emit();
        }
    }
    if !work.cut_reruns.is_empty() {
        for rerun in std::mem::take(&mut work.cut_reruns) {
            if let Some(window) = rerun.window.upgrade() {
                window.add_settle_hook(Box::new(move || rerun_cut(rerun)));
            }
        }
    }
    if !(work.drop_after_unlock.is_empty() && work.released.is_empty()) {
        // The step's other references and its released generations go before its spawns,
        // so an idle old child released here is freed before its task exists.
        let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();
        drop(std::mem::take(&mut work.drop_after_unlock));
        crate::engine::lifetime::support::edges::release_generation(std::mem::take(&mut work.released));
    }
    if !(work.spawns.is_empty() && work.resumes.is_empty()) {
        let mut spawns: Spawns = std::mem::take(&mut work.spawns);
        for weak in std::mem::take(&mut work.resumes) {
            if let Some(node) = weak.upgrade()
                && queue_if_runnable(&node)
            {
                spawns.push(node);
            }
        }
        if spawns.len() > 1 {
            spawns.sort_by_key(|node: &NodeRef| node.header().id);
            spawns.dedup_by_key(|node: &mut NodeRef| node.header().id);
        }
        if !spawns.is_empty() {
            crate::engine::exec::fast_path::dispatch(spawns);
        }
    }
    if !work.stabilized.is_empty() {
        for stamps in std::mem::take(&mut work.stabilized) {
            stamps.wake();
        }
    }
    if !work.wakes.is_empty() {
        for run in std::mem::take(&mut work.wakes) {
            run.wake();
        }
    }
    let closes: PropagationWindowTokens = std::mem::take(&mut work.closes);
    progress::bump();
    if work.allocates_nothing() {
        // Drained, its tokens taken and no buffer made: dropping it would only test empty parts.
        std::mem::forget(work);
    }
    // Otherwise it drops in place, which moving it into `drop` would copy first.
    closes
}

/// Queues a run of an idle node that has work left, as one its creator gated; true if it did.
pub(super) fn queue_if_runnable(node: &NodeRef) -> bool {
    let mut guard: SchedulingLockGuard<'_> = node.header().lock_scheduling();
    // A plain source has no run state, and nothing to run.
    let ready: bool = guard.run_state().is_some_and(|runs: &RunSchedule| {
        runs.run_in_flight.is_none()
            && (!runs.handover.is_empty() || runs.entries.values().any(|entry: &OpenEntry| entry.is_ready()))
    });
    let queue: bool = ready && !guard.queued && !node.header().is_ghost();
    if queue {
        guard.queued = true;
    }
    queue
}

/// Starts a gated node again, if it has work left (spec §7.2, Creator order).
pub(crate) fn resume(node: &NodeRef) {
    if queue_if_runnable(node) {
        let mut work: AfterUnlock = AfterUnlock::default();
        work.spawns.push(node.clone());
        drain(work);
    }
}

/// Hands the nodes this creator gated to `work`, to start again; they gate again if it still decides them.
pub(super) fn wake_gated(sched: &mut SchedulingState, work: &mut AfterUnlock) {
    let Some(creations) = sched.creations.as_deref_mut() else {
        return;
    };
    if creations.awaiting_creator_decision.is_empty() {
        return;
    }
    work.resumes.extend(
        creations
            .awaiting_creator_decision
            .drain(..)
            .map(|(_, weak): (NodeId, crate::engine::graph::node::WeakNodeRef)| weak),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::api::options::{Options, Policies};
    use crate::api::site::SupportHeldCounter;
    use crate::engine::graph::ids::RunId;
    use crate::engine::graph::node::WeakNodeRef;
    use crate::engine::graph::scheduling::run_slot::ServedList;
    use crate::engine::graph::scope::Scope;
    use crate::expand::options::DefaultComparator;
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::Ordering;

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SupportHeldCounter = SupportHeldCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

    /// A source node, which needs no runtime, whose references the tests count.
    fn source() -> SourceHandle<u32> {
        crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None)
    }

    /// A node with a body but no code, which needs no runtime, whose references the tests count.
    fn node_with_body_and_no_code() -> SourceHandle<u32> {
        crate::expand::create::node_with_body_and_no_code(&SITE, &[], Policies::new())
    }

    /// A run's control for no node, whose references the tests count.
    fn control() -> Arc<RunControl> {
        let node: WeakNodeRef = crate::engine::graph::node::dangling();
        Arc::new(RunControl::new(node, None, Scope::new()))
    }

    /// What a step holds references to: a node, two run controls and three propagation windows of one scope.
    struct Counted {
        node: SourceHandle<u32>,
        controls: [Arc<RunControl>; 2],
        scope: Arc<Scope>,
        windows: [Arc<PropagationWindow>; 3],
    }

    impl Counted {
        fn new() -> Counted {
            let scope: Arc<Scope> = Scope::new();
            let windows: [Arc<PropagationWindow>; 3] = std::array::from_fn(|_: usize| PropagationWindow::root(&scope));
            Counted { node: node_with_body_and_no_code(), controls: [control(), control()], scope, windows }
        }

        fn node(&self) -> NodeRef {
            self.node.node.erased()
        }

        /// A release from the node, which it holds, to no child.
        fn release(&self) -> Release {
            let node: NodeRef = self.node();
            Release {
                from: node,
                readers: Readers::new(),
                window: self.windows[0].id,
                carry: Stamp::NONE,
                since: Stamp::NONE,
                writers: WriterSet::default(),
                origin: None,
                uncounted: None,
            }
        }

        /// Fills `work`'s parts with references, its tokens spilled if `spill`, else inline.
        fn fill(&self, work: &mut AfterUnlock, spill: bool) {
            let held: &[Arc<PropagationWindow>] = if spill { &self.windows } else { &self.windows[..1] };
            for window in held {
                window.open_token();
                window.open_token();
                work.closes.add(window.clone(), 2);
            }
            work.release(self.release());
            work.wakes.extend(self.controls.iter().cloned());
            work.drop_after_unlock.push(self.node());
            work.resumes.push(Arc::downgrade(&self.node()));
        }

        /// Asserts that every reference the step held is back and every token it held closed.
        fn returned(self) {
            assert_eq!(
                Arc::strong_count(self.node.node.typed().expect("a node's own handle")),
                1,
                "the node is still referred to"
            );
            assert_eq!(
                Arc::weak_count(self.node.node.typed().expect("a node's own handle")),
                0,
                "the node is still referred to weakly"
            );
            for control in &self.controls {
                assert_eq!(Arc::strong_count(control), 1, "a run's control is still referred to");
            }
            for window in &self.windows {
                assert_eq!(Arc::strong_count(window), 1, "propagation window {} is still referred to", window.id);
                window.close_token();
            }
            assert!(self.scope.is_settled(), "a token the step held was left open");
        }
    }

    #[test]
    fn a_drained_step_returns_every_reference() {
        for spill in [false, true] {
            let counted: Counted = Counted::new();
            let mut work: AfterUnlock = AfterUnlock::default();
            counted.fill(&mut work, spill);
            assert!(!work.allocates_nothing());
            drain(work);
            counted.returned();
        }
    }

    #[test]
    fn a_step_dropped_while_unwinding_returns_every_reference() {
        for spill in [false, true] {
            let counted: Counted = Counted::new();
            let filled: std::thread::Result<()> = std::panic::catch_unwind(AssertUnwindSafe(|| {
                let mut work: AfterUnlock = AfterUnlock::default();
                counted.fill(&mut work, spill);
                panic!("unwinding through a step");
            }));
            assert!(filled.is_err());
            counted.returned();
        }
    }

    #[test]
    fn only_a_step_that_holds_nothing_allocates_nothing() {
        let counted: Counted = Counted::new();
        assert!(AfterUnlock::default().allocates_nothing());
        // Tokens held inline allocate nothing, but forgetting them would leave them open.
        let mut work: AfterUnlock = AfterUnlock::default();
        counted.windows[0].open_token();
        work.closes.push(counted.windows[0].clone());
        assert!(!work.allocates_nothing());
        drain(work);
        // One run readied is held inline, and forgetting it would leak the node.
        let mut work: AfterUnlock = AfterUnlock::default();
        work.spawns.push(counted.node());
        assert!(!work.allocates_nothing());
        work.spawns.clear();
        drop(work);
        // A part that has held something keeps its buffer, which forgetting the step would leak.
        let parts: [fn(&mut AfterUnlock, &Counted); 9] = [
            |work: &mut AfterUnlock, counted: &Counted| work.release(counted.release()),
            |work: &mut AfterUnlock, counted: &Counted| work.spawns.extend([counted.node(), counted.node()]),
            |work: &mut AfterUnlock, counted: &Counted| work.wakes.push(counted.controls[0].clone()),
            |work: &mut AfterUnlock, _: &Counted| {
                work.diags.push(DiagnosticAfterUnlock::Superseded { site: &SITE, run: RunId::NONE })
            },
            |work: &mut AfterUnlock, counted: &Counted| work.drop_after_unlock.push(counted.node()),
            |work: &mut AfterUnlock, counted: &Counted| work.released.push(counted.node()),
            |work: &mut AfterUnlock, counted: &Counted| work.resumes.push(Arc::downgrade(&counted.node())),
            |work: &mut AfterUnlock, counted: &Counted| {
                let (node, window): (WeakNodeRef, std::sync::Weak<PropagationWindow>) =
                    (Arc::downgrade(&counted.node()), Arc::downgrade(&counted.windows[0]));
                work.cut_reruns.push(CutRerun { node, window, writers: WriterSet::default(), run_at_cut: RunId::NONE });
            },
            |work: &mut AfterUnlock, counted: &Counted| work.stabilized.push(counted.node().header().stamps.clone()),
        ];
        for part in parts {
            let mut work: AfterUnlock = AfterUnlock::default();
            part(&mut work, &counted);
            assert!(!work.allocates_nothing());
            work.releases.clear();
            work.spawns.clear();
            work.wakes.clear();
            work.diags.clear();
            work.drop_after_unlock.clear();
            work.released.clear();
            work.resumes.clear();
            work.cut_reruns.clear();
            work.stabilized.clear();
            assert!(!work.allocates_nothing(), "an emptied part keeps its buffer");
        }
        counted.returned();
    }

    #[test]
    fn a_step_is_drained_only_while_every_part_of_it_is_empty() {
        let counted: Counted = Counted::new();
        let node: NodeRef = counted.node();
        type Fill<'a> = Box<dyn Fn(&mut AfterUnlock) + 'a>;
        let parts: Vec<(&str, Fill<'_>)> = vec![
            ("releases", Box::new(|work: &mut AfterUnlock| work.release(counted.release()))),
            ("spawns", Box::new(|work: &mut AfterUnlock| work.spawns.push(counted.node()))),
            ("wakes", Box::new(|work: &mut AfterUnlock| work.wakes.push(counted.controls[0].clone()))),
            (
                "closes",
                Box::new(|work: &mut AfterUnlock| {
                    counted.windows[0].open_token();
                    work.closes.add(counted.windows[0].clone(), 1);
                }),
            ),
            (
                "diags",
                Box::new(|work: &mut AfterUnlock| {
                    work.diags.push(DiagnosticAfterUnlock::Superseded { site: &SITE, run: RunId::NONE })
                }),
            ),
            ("keep", Box::new(|work: &mut AfterUnlock| work.drop_after_unlock.push(counted.node()))),
            ("released", Box::new(|work: &mut AfterUnlock| work.released.push(counted.node()))),
            ("resumes", Box::new(|work: &mut AfterUnlock| work.resumes.push(Arc::downgrade(&node)))),
            (
                "cut_reruns",
                Box::new(|work: &mut AfterUnlock| {
                    work.cut_reruns.push(CutRerun {
                        node: Arc::downgrade(&node),
                        window: std::sync::Weak::new(),
                        writers: WriterSet::default(),
                        run_at_cut: RunId::NONE,
                    });
                }),
            ),
            (
                "stabilized",
                Box::new(|work: &mut AfterUnlock| {
                    work.stabilized(node.header(), crate::engine::graph::ids::next_stamp())
                }),
            ),
        ];
        for (name, fill) in parts {
            let mut work: AfterUnlock = AfterUnlock::default();
            assert!(work.is_drained());
            fill(&mut work);
            assert!(!work.is_drained(), "{name} holds something");
            // Left undrained on purpose: only the check is under test.
            std::mem::forget(work);
        }
    }

    #[test]
    fn a_node_is_kept_only_where_the_step_holds_its_last_reference() {
        let handle: SourceHandle<u32> = source();
        let shared: NodeRef = handle.node.erased();
        let mut work: AfterUnlock = AfterUnlock::default();
        work.drop_after_unlock(shared.clone());
        assert!(work.drop_after_unlock.is_empty(), "another reference holds it");
        drop((handle, shared));
        let only: NodeRef = source().node.erased();
        assert_eq!(Arc::strong_count(&only), 1, "the handle is gone");
        work.drop_after_unlock(only);
        assert_eq!(work.drop_after_unlock.len(), 1, "the step holds its last reference");
        work.drop_after_unlock.clear();
        drain(work);
    }

    #[test]
    fn an_idle_node_with_work_left_is_queued_once_unless_it_is_a_ghost() {
        use crate::engine::graph::scheduling::entries::{OpenEntry, RunReason};
        let scope: Arc<Scope> = Scope::new();
        let ready = |due: RunReason| -> OpenEntry {
            let mut entry: OpenEntry = OpenEntry::new(PropagationWindow::root(&scope));
            entry.due = due;
            entry
        };
        // (an entry due as given, a handover, a run in flight, queued, a ghost) -> queued now
        let table: [(Option<RunReason>, bool, bool, bool, bool, bool); 7] = [
            (Some(RunReason::RUNNABLE), false, false, false, false, true),
            (None, true, false, false, false, true),
            (None, false, false, false, false, false),
            (Some(RunReason::FIRST), false, false, false, false, false),
            (Some(RunReason::RUNNABLE), false, true, false, false, false),
            (Some(RunReason::RUNNABLE), false, false, true, false, false),
            (Some(RunReason::RUNNABLE), false, false, false, true, false),
        ];
        for (due, handover, run, queued, ghost, queues) in table {
            let counted: Counted = Counted::new();
            let node: NodeRef = counted.node();
            {
                let mut sched: SchedulingLockGuard<'_> = node.header().lock_scheduling();
                sched.queued = queued;
                if let Some(due) = due {
                    let entry: OpenEntry = ready(due);
                    let window: PropagationWindowId = entry.window.id;
                    sched.body_run_state().entries.get_or_insert_with(window, || entry);
                }
                if handover {
                    sched.body_run_state().handover.push(ServedPropagationWindow {
                        window: PropagationWindow::root(&scope),
                        writers: WriterSet::default(),
                        tokens: 0,
                        released: true,
                        carry: Stamp::NONE,
                        children_counted: true,
                    });
                }
                if run {
                    sched.body_run_state().run_in_flight = Some(RunSlot {
                        id: RunId::NONE,
                        control: counted.controls[0].clone(),
                        served: ServedList::new(),
                        restart: false,
                        protected: false,
                    });
                }
            }
            if ghost {
                node.header().phase.fetch_or(crate::engine::graph::header::phase::GHOST, Ordering::SeqCst);
            }
            assert_eq!(queue_if_runnable(&node), queues, "{due:?} {handover} {run} {queued} {ghost}");
            assert_eq!(node.header().lock_scheduling().queued, queued || queues);
            let mut sched: SchedulingLockGuard<'_> = node.header().lock_scheduling();
            sched.body_run_state().run_in_flight = None;
            sched.body_run_state().entries = Default::default();
        }
    }

    #[test]
    fn the_nodes_a_creator_gated_are_handed_on_to_start_again() {
        let counted: Counted = Counted::new();
        let node: NodeRef = counted.node();
        let mut sched: Box<SchedulingState> = SchedulingState::with_run_state();
        let mut work: AfterUnlock = AfterUnlock::default();
        wake_gated(&mut sched, &mut work);
        assert!(work.resumes.is_empty());
        sched.creations_mut().awaiting_creator_decision.push((node.header().id, Arc::downgrade(&node)));
        wake_gated(&mut sched, &mut work);
        assert_eq!(work.resumes.len(), 1);
        assert!(sched.creations_mut().awaiting_creator_decision.is_empty());
        work.resumes.clear();
        drain(work);
    }

    #[test]
    fn an_unreleased_record_is_folded_into_its_open_entry_or_released_at_once() {
        use crate::engine::graph::scheduling::entries::{OpenEntriesByPropagationWindow, OpenEntry};
        let counted: Counted = Counted::new();
        let node: NodeRef = counted.node();
        let record = |children_counted: bool| -> ServedPropagationWindow {
            ServedPropagationWindow {
                window: counted.windows[0].clone(),
                writers: WriterSet::default(),
                tokens: 0,
                released: false,
                carry: crate::engine::graph::ids::next_stamp(),
                children_counted,
            }
        };
        let mut entries: OpenEntriesByPropagationWindow = OpenEntriesByPropagationWindow::default();
        let mut work: AfterUnlock = AfterUnlock::default();
        assert!(release_or_fold(&mut entries, &node, &record(true), Stamp::NONE, &mut work), "no entry: released");
        assert_eq!(work.releases.len(), 1);
        let mut entry: OpenEntry = OpenEntry::new(counted.windows[0].clone());
        entry.children_counted = false;
        entries.get_or_insert_with(counted.windows[0].id, || entry);
        let later: ServedPropagationWindow = record(true);
        assert!(!release_or_fold(&mut entries, &node, &later, Stamp::NONE, &mut work), "an entry: folded");
        let folded: &OpenEntry = entries.get(&counted.windows[0].id).expect("kept");
        assert_eq!((folded.children_counted, folded.carry), (true, later.carry), "it counts for the entry's release");
        assert_eq!(work.releases.len(), 1);
        work.releases.clear();
        drain(work);
    }
}
