// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A step's gathered work, carried out once its locks are released (spec §11.4, step 1).

use std::sync::Arc;

use crate::Site;
use crate::engine::diag::Diag;
use crate::engine::graph::epoch::{Epoch, Tokens};
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{EpochId, NodeId, Stamp};
use crate::engine::graph::node::{Children, NodeRef};
use crate::engine::graph::sched::entries::{Entries, Entry};
use crate::engine::graph::sched::run_slot::{RunSlot, Served};
use crate::engine::graph::sched::{LetGo, RunSchedule, Sched, SchedGuard};
use crate::engine::graph::sets::WriterSet;
use crate::engine::protocol::propagate::{Carry, CutRerun, release_children, rerun_cut};
use crate::engine::run::control::RunControl;
use crate::testing::progress;

/// Runs to wake once a step's locks are released.
pub(super) type Wakes = Vec<Arc<RunControl>>;

/// Runs a step readies; most ready one, held inline, so they allocate nothing.
pub(crate) type Spawns = smallvec::SmallVec<[NodeRef; 1]>;

/// A parent telling its waiting children that it settled an epoch.
pub(crate) struct Release {
    pub(super) from: NodeId,
    /// The parent, held until the release is carried out unless the step's caller holds it (spec §10.1).
    pub(super) hold: Option<NodeRef>,
    /// The parent's subscribers when the release was gathered: those its obligation counted.
    pub(super) children: Children,
    /// The epoch released; the entries a counted release reaches hold it.
    pub(super) epoch: EpochId,
    /// Change stamp to compare against each child's last run, or 0.
    pub(super) carry: Stamp,
    pub(super) writers: WriterSet,
    pub(super) origin: Option<&'static Site>,
    /// `None` if the children were counted for it; else its epoch, held, as an uncounted release
    /// opens the entries a change needs there (spec §7.2, Releasing).
    pub(super) uncounted: Option<Arc<Epoch>>,
}

impl Release {
    /// A run's record released as it stands; `address_releases` fills in the children. The step
    /// that gathers it is its node's own, whose caller holds the node until the step is drained.
    pub(super) fn unaddressed(from: &NodeRef, record: &Served) -> Release {
        Release {
            from: from.header().id,
            hold: None,
            children: Children::new(),
            epoch: record.epoch.id,
            carry: record.carry,
            writers: record.writers.clone(),
            origin: None,
            uncounted: (!record.framed).then(|| record.epoch.clone()),
        }
    }
}

/// Folds an unreleased record into its epoch's open entry, whose close releases it, or else releases
/// it now; true if released, for `address_releases` to count.
pub(super) fn release_or_fold(entries: &mut Entries, from: &NodeRef, record: &Served, work: &mut AfterUnlock) -> bool {
    match entries.get_mut(&record.epoch.id) {
        Some(entry) => {
            entry.carry = entry.carry.max(record.carry);
            entry.writers.union(&record.writers);
            entry.framed |= record.framed;
            false
        }
        None => {
            work.release(Release::unaddressed(from, record));
            true
        }
    }
}

impl RunSlot {
    /// Marks the run in flight to restart and cancels it; the caller wakes it unless it is polling.
    pub(super) fn supersede(&mut self, site: &'static Site, work: &mut AfterUnlock) {
        self.restart = true;
        self.shared.cancel();
        work.diags.push(Diag::Superseded { site, run: self.id });
    }
}

/// Actions gathered under locks and carried out after unlocking.
pub(crate) struct AfterUnlock {
    pub(super) releases: Vec<Release>,
    pub(super) spawns: Spawns,
    pub(super) wakes: Wakes,
    pub(super) closes: Tokens,
    pub(super) diags: Vec<Diag>,
    /// Strong references taken from weak lists, dropped only after every lock is released.
    pub(super) keep: Vec<NodeRef>,
    /// Generations released by this step, let go of before its spawns.
    pub(super) released: Vec<NodeRef>,
    /// Created nodes their creator gated, to start again once it has moved on.
    pub(super) resumes: Vec<crate::engine::graph::node::WeakNodeRef>,
    /// Writers cut in an epoch, to rerun once it has settled.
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
            closes: Tokens::new(),
            diags: Vec::new(),
            keep: Vec::new(),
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
    pub(super) fn take_generation(&mut self, sched: &mut Sched) {
        let let_go: LetGo = sched.take_generation(&mut self.released);
        crate::engine::lifetime::support::edges::creations_lost(&self.released, let_go);
    }

    /// Lets go of `sched`'s holdover after the step's locks are released, as `take_generation` does its generation.
    pub(super) fn drain_holdover(&mut self, sched: &mut Sched) {
        let let_go: LetGo = sched.drain_holdover(&mut self.released);
        crate::engine::lifetime::support::edges::creations_lost(&self.released, let_go);
    }

    /// Holds `node` until the step's other references go, unless dropping it frees nothing.
    pub(super) fn keep(&mut self, node: NodeRef) {
        if Arc::strong_count(&node) == 1 {
            self.keep.push(node);
        }
    }

    /// Whether no part holds anything or has a buffer, so that forgetting it frees nothing.
    fn allocates_nothing(&self) -> bool {
        // Every part is named, so a part added later does not compile until it is weighed here.
        let AfterUnlock { releases, spawns, wakes, closes, diags, keep, released, resumes, cut_reruns, stabilized }: &AfterUnlock =
            self;
        releases.capacity() == 0
            // Held inline, a run readied would be forgotten with it, as tokens would.
            && spawns.is_empty()
            && !spawns.spilled()
            && wakes.capacity() == 0
            && closes.owns_nothing()
            && diags.capacity() == 0
            && keep.capacity() == 0
            && released.capacity() == 0
            && resumes.capacity() == 0
            && cut_reruns.capacity() == 0
            && stabilized.capacity() == 0
    }

    fn is_drained(&self) -> bool {
        let AfterUnlock { releases, spawns, wakes, closes, diags, keep, released, resumes, cut_reruns, stabilized }: &AfterUnlock =
            self;
        releases.is_empty()
            && spawns.is_empty()
            && wakes.is_empty()
            && closes.is_empty()
            && diags.is_empty()
            && keep.is_empty()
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
    drain_deferred(work).close();
}

/// Like `drain`, but hands the token closes back to the caller.
pub(crate) fn drain_deferred(mut work: AfterUnlock) -> Tokens {
    // Most steps leave most parts empty; each runs only if it holds something, in the order below
    // (spec §11.4, step 1), so an empty step costs a few tests.
    if !work.releases.is_empty() {
        // In the order gathered: the releases a batch adds form the next batch.
        let mut batch: Vec<Release> = Vec::new();
        while !work.releases.is_empty() {
            std::mem::swap(&mut batch, &mut work.releases);
            for Release { from, hold, children, epoch, carry, writers, origin, uncounted } in batch.drain(..) {
                let carry: Carry<'_> = Carry { stamp: carry, uncounted: uncounted.as_ref() };
                release_children(from, children, epoch, carry, &writers, origin, &mut work);
                if let Some(node) = hold {
                    work.keep(node);
                }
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
            if let Some(epoch) = rerun.epoch.upgrade() {
                epoch.on_settle(Box::new(move || rerun_cut(rerun)));
            }
        }
    }
    if !(work.keep.is_empty() && work.released.is_empty()) {
        // The step's other references and its released generations go before its spawns,
        // so an idle old child released here is freed before its task exists.
        let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();
        drop(std::mem::take(&mut work.keep));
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
    let closes: Tokens = std::mem::take(&mut work.closes);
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
    let mut guard: SchedGuard<'_> = node.header().lock_sched();
    // A plain source has no run state, and nothing to run.
    let ready: bool = guard.run_state().is_some_and(|runs: &RunSchedule| {
        runs.run.is_none() && (!runs.handover.is_empty() || runs.entries.values().any(|entry: &Entry| entry.is_ready()))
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
pub(super) fn wake_gated(sched: &mut Sched, work: &mut AfterUnlock) {
    let Some(creations) = sched.creations.as_deref_mut() else {
        return;
    };
    if creations.gated.is_empty() {
        return;
    }
    work.resumes
        .extend(creations.gated.drain(..).map(|(_, weak): (NodeId, crate::engine::graph::node::WeakNodeRef)| weak));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handle::SourceNode;
    use crate::api::options::{Options, Policies};
    use crate::api::site::SiteCounter;
    use crate::engine::graph::ids::RunId;
    use crate::engine::graph::node::{Node, WeakNodeRef};
    use crate::engine::graph::scope::Scope;
    use crate::expand::options::DefaultComparator;
    use std::panic::AssertUnwindSafe;

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SiteCounter = SiteCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

    /// A source node, which needs no runtime, whose references the tests count.
    fn source() -> SourceNode<u32> {
        crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None)
    }

    /// A run's control for no node, whose references the tests count.
    fn control() -> Arc<RunControl> {
        let node: WeakNodeRef = std::sync::Weak::<Node<u32, crate::engine::graph::parts::DerivedParts>>::new();
        Arc::new(RunControl::new(node, None, Scope::new(), RunId::NONE))
    }

    /// What a step holds references to: a node, two run controls and three epochs of one scope.
    struct Counted {
        node: SourceNode<u32>,
        controls: [Arc<RunControl>; 2],
        scope: Arc<Scope>,
        epochs: [Arc<Epoch>; 3],
    }

    impl Counted {
        fn new() -> Counted {
            let scope: Arc<Scope> = Scope::new();
            let epochs: [Arc<Epoch>; 3] = std::array::from_fn(|_: usize| Epoch::root(&scope));
            Counted { node: source(), controls: [control(), control()], scope, epochs }
        }

        fn node(&self) -> NodeRef {
            self.node.node.erased()
        }

        /// A release from the node, which it holds, to no child.
        fn release(&self) -> Release {
            let node: NodeRef = self.node();
            Release {
                from: node.header().id,
                hold: Some(node),
                children: Children::new(),
                epoch: self.epochs[0].id,
                carry: Stamp::NONE,
                writers: WriterSet::default(),
                origin: None,
                uncounted: None,
            }
        }

        /// Fills `work`'s parts with references, its tokens spilled if `spill`, else inline.
        fn fill(&self, work: &mut AfterUnlock, spill: bool) {
            let held: &[Arc<Epoch>] = if spill { &self.epochs } else { &self.epochs[..1] };
            for epoch in held {
                epoch.open_token();
                epoch.open_token();
                work.closes.add(epoch.clone(), 2);
            }
            work.release(self.release());
            work.wakes.extend(self.controls.iter().cloned());
            work.keep.push(self.node());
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
            for epoch in &self.epochs {
                assert_eq!(Arc::strong_count(epoch), 1, "epoch {} is still referred to", epoch.id);
                epoch.close_token();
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
        counted.epochs[0].open_token();
        work.closes.push(counted.epochs[0].clone());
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
            |work: &mut AfterUnlock, _: &Counted| work.diags.push(Diag::Superseded { site: &SITE, run: RunId::NONE }),
            |work: &mut AfterUnlock, counted: &Counted| work.keep.push(counted.node()),
            |work: &mut AfterUnlock, counted: &Counted| work.released.push(counted.node()),
            |work: &mut AfterUnlock, counted: &Counted| work.resumes.push(Arc::downgrade(&counted.node())),
            |work: &mut AfterUnlock, counted: &Counted| {
                let (node, epoch): (WeakNodeRef, std::sync::Weak<Epoch>) =
                    (Arc::downgrade(&counted.node()), Arc::downgrade(&counted.epochs[0]));
                work.cut_reruns.push(CutRerun { node, epoch, writers: WriterSet::default() });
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
            work.keep.clear();
            work.released.clear();
            work.resumes.clear();
            work.cut_reruns.clear();
            work.stabilized.clear();
            assert!(!work.allocates_nothing(), "an emptied part keeps its buffer");
        }
        counted.returned();
    }
}
