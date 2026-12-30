// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loads: the values a node awaits, its own or an output's, which its body emitted or `load` brought from outside. The
//! node holds the load of its latest write, and beside it the one it lets land first, so that a node whose body reruns
//! faster than its loads finish still gets values (spec §3.6, §3.7, §8).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Waker;

use smallvec::SmallVec;

use crate::NodeValue;
use crate::engine::graph::async_block::BlockHeldInPlace;
use crate::engine::graph::ids::RunId;
use crate::engine::graph::outputs::AnyValue;
#[cfg(feature = "test-util")]
use crate::engine::graph::scope::{HoldsNodesForNow, Scope};
use crate::engine::lifetime::drops;
use crate::engine::protocol::batch;
use crate::engine::protocol::first_poll::HeldWindows;
use crate::engine::run::load::{LoadTask, UnstartedLoad};
use crate::engine::sync::{AtomicBool, Mutex, MutexGuard};

/// A value a node awaits, once it is there; none where it turns out to be no value, as `()` is for a node that emits.
pub(crate) type ValueOnceThere = Pin<Box<dyn Future<Output = Option<AnyValue>> + Send>>;

/// What `future` gives, as its load awaits it.
pub(crate) fn once_there<T: NodeValue>(future: impl Future<Output = T> + Send + 'static) -> ValueOnceThere {
    Box::pin(async move { Some(Arc::new(future.await) as AnyValue) })
}

/// What a load that a body gave shares with those its code hands over, itself or through others, and what its keyed node
/// keeps of it.
pub(crate) struct GivenLoad {
    /// The output it is for, by its index; none for the node's own value.
    pub(crate) output: Option<u32>,
    /// Whether an emit in that code was refused, so that a block that gives the load again starts it anew; written and read
    /// while the node's block is held in place (spec §4.7).
    had_an_emit_refused: AtomicBool,
}

impl GivenLoad {
    fn new(output: Option<u32>) -> Arc<GivenLoad> {
        Arc::new(GivenLoad { output, had_an_emit_refused: AtomicBool::new(false) })
    }

    /// Notes that an emit in its code was refused, with the block held in place.
    pub(crate) fn note_a_refused_emit(&self) {
        self.had_an_emit_refused.store(true, Ordering::Relaxed);
    }

    /// Whether an emit in its code was refused, with the block held in place.
    pub(crate) fn had_an_emit_refused(&self) -> bool {
        self.had_an_emit_refused.load(Ordering::Relaxed)
    }
}

/// A load, shared by the node that awaits it and the task that polls it.
pub(crate) struct Load {
    /// The output it is for, by its index; none for the node's own value.
    pub(crate) output: Option<u32>,
    /// The load that a body gave whose code handed this one over, or this one itself.
    pub(crate) given: Arc<GivenLoad>,
    waker: Mutex<Option<Waker>>,
    /// The scope it was made in, and what holds nodes of it from when the load is dropped until its last reference goes,
    /// which its task holds beside its future; `lithia::testing::live_nodes` alone reads it.
    #[cfg(feature = "test-util")]
    stopped: (Arc<Scope>, Mutex<Option<HoldsNodesForNow>>),
}

impl Load {
    /// One for `output` that a body gives, or that `load` brings.
    pub(crate) fn new(output: Option<u32>) -> Arc<Load> {
        Load::given_with(output, GivenLoad::new(output))
    }

    /// One for `output` that the code of `by` hands over.
    pub(crate) fn handed_over_by(by: &Load, output: Option<u32>) -> Arc<Load> {
        Load::given_with(output, by.given.clone())
    }

    fn given_with(output: Option<u32>, given: Arc<GivenLoad>) -> Arc<Load> {
        Arc::new(Load {
            output,
            given,
            waker: Mutex::new(None),
            #[cfg(feature = "test-util")]
            stopped: (crate::engine::context::current_scope(), Mutex::new(None)),
        })
    }

    /// Has `waker` woken once the load is dropped.
    pub(crate) fn set_waker(&self, waker: &Waker) {
        let mut slot: MutexGuard<'_, Option<Waker>> = self.waker.lock();
        match slot.as_ref() {
            Some(existing) if existing.will_wake(waker) => {}
            _ => *slot = Some(waker.clone()),
        }
    }

    /// Wakes its task, which ends once it finds the load no longer awaited; called with no lock held.
    fn wake(&self) {
        #[cfg(feature = "test-util")]
        {
            let (scope, held): &(Arc<Scope>, Mutex<Option<HoldsNodesForNow>>) = &self.stopped;
            *held.lock() = Some(HoldsNodesForNow::of(scope));
        }
        let waker: Option<Waker> = self.waker.lock().clone();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Who brought a load, which decides what drops it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadOwner {
    /// A run of the node's body, which emitted it, or whose block gave it again.
    Run(RunId),
    /// A run of the node's body, but its latest block gave it no more: what its code emits elsewhere is that of an earlier
    /// run (spec §4.7).
    BlockBefore,
    /// Whoever called `load`.
    Outside,
}

/// A load as its node holds it.
struct AwaitedLoad {
    load: Arc<Load>,
    owner: LoadOwner,
    /// Its task, while the load waits and has one.
    task: Option<Box<LoadTask>>,
    /// The windows it was handed over in wait for its first poll, which says whether its node is `Pending` in them.
    first_poll_due: bool,
}

/// The loads a node awaits: those under way, and the one that waits for them to end.
pub(crate) struct AwaitedLoads {
    /// The load let land, then what its own code handed the node in turn, each by the code of the one before: a load is
    /// a run of its node, whose emits are items of it and end nothing before them (spec §3.6). Never empty.
    under_way: SmallVec<[AwaitedLoad; 1]>,
    /// It took over from a load that a rerun dropped, so it is let land: a newer run's load waits beside it.
    protected: bool,
    /// The newest run's load, the latest write, which starts once the protected one has given a value or ended.
    waiting: Option<AwaitedLoad>,
    /// The windows that wait for the first polls of what is awaited, held while one of those under way is yet to end.
    held: HeldWindows,
}

/// What a node awaits, if anything: boxed, as most nodes never await a load.
pub(crate) type AwaitedLoadsSlot = Option<Box<AwaitedLoads>>;

/// What became of the task of a load handed over.
pub(crate) enum TaskTakenIn {
    /// The load is under way: its task starts.
    Starts(Box<LoadTask>),
    /// It waits for another, and its task with it.
    Waits,
    /// It was dropped meanwhile; the task is given back, to drop once no lock is held.
    Dropped(Box<LoadTask>),
}

/// What a load under way gave its node.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadGave {
    /// A value, as its last act.
    LastValue,
    /// None: it has ended, or failed, and what its code handed over goes on, as what a body did (spec §9.1).
    NoValue,
    /// A value its own code emitted: it goes on.
    Item,
}

/// What a load under way changed as it gave its node something.
#[derive(Default)]
pub(crate) struct LoadStep {
    /// The loads it dropped, and the windows for the step to deliver into.
    pub(crate) dropped: DroppedLoads,
    /// The task of the load that waited for it, to start, if it was taken in by now.
    pub(crate) next: Option<Box<LoadTask>>,
}

impl AwaitedLoads {
    fn of(load: AwaitedLoad) -> Box<AwaitedLoads> {
        let under_way: SmallVec<[AwaitedLoad; 1]> = smallvec::smallvec![load];
        Box::new(AwaitedLoads { under_way, protected: false, waiting: None, held: HeldWindows::default() })
    }

    /// `load`, which a node that awaits nothing any more was handed: dropped as it comes.
    pub(crate) fn refused(load: Arc<Load>, owner: LoadOwner) -> DroppedLoads {
        DroppedLoads::of(Some(AwaitedLoads::of(AwaitedLoad { load, owner, task: None, first_poll_due: true })))
    }

    /// `load`, the latest write to the node, takes its place in `slot`, whose windows then wait for it; the loads it
    /// drops.
    pub(crate) fn place(slot: &mut AwaitedLoadsSlot, load: Arc<Load>, owner: LoadOwner) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        let next: AwaitedLoad = AwaitedLoad { load, owner, task: None, first_poll_due: true };
        let Some(awaited) = slot else {
            *slot = Some(AwaitedLoads::of(next));
            return dropped;
        };
        let under_way: LoadOwner = awaited.owner_under_way();
        let of_a_rerun: bool = owner != under_way && owner != LoadOwner::Outside && under_way != LoadOwner::Outside;
        if of_a_rerun && awaited.protected {
            // Of the runs that came meanwhile, the last one's load alone waits.
            dropped.loads.extend(awaited.waiting.replace(next));
            return dropped;
        }
        // A later emit of the same run stands in for the load it drops, protected as that was.
        awaited.protected = of_a_rerun || (awaited.protected && owner == awaited.owner_under_way());
        dropped.loads.extend(awaited.under_way.drain(..));
        dropped.loads.extend(awaited.waiting.take());
        awaited.under_way.push(next);
        dropped
    }

    /// `load`, which the code of `by` handed over, takes its place beside `by` in `slot`, brought by whom that was, in that
    /// of what the code handed over before; the loads it drops. None if `by` was dropped (spec §3.6).
    pub(crate) fn place_beside(slot: &mut AwaitedLoadsSlot, by: &Arc<Load>, load: Arc<Load>) -> Option<DroppedLoads> {
        let awaited: &mut AwaitedLoads = slot.as_mut()?;
        let at: usize = awaited.place_of(by)?;
        let owner: LoadOwner = awaited.under_way[at].owner;
        let loads: Vec<AwaitedLoad> = awaited.under_way.drain(at + 1..).collect();
        awaited.under_way.push(AwaitedLoad { load, owner, task: None, first_poll_due: true });
        Some(DroppedLoads { loads, ..DroppedLoads::default() })
    }

    /// Where `load` stands among those under way.
    fn place_of(&self, load: &Arc<Load>) -> Option<usize> {
        self.under_way.iter().position(|held: &AwaitedLoad| Arc::ptr_eq(&held.load, load))
    }

    /// Whether `load` is under way, so that its values land.
    pub(crate) fn is_under_way(&self, load: &Arc<Load>) -> bool {
        self.place_of(load).is_some()
    }

    /// Whether `load` is under way, and `owner` brought it.
    pub(crate) fn is_under_way_for(&self, load: &Arc<Load>, owner: LoadOwner) -> bool {
        self.place_of(load).is_some_and(|at: usize| self.under_way[at].owner == owner)
    }

    /// Whether the first poll of all that is under way is yet to end.
    pub(crate) fn first_poll_is_due(&self) -> bool {
        self.under_way.iter().all(|held: &AwaitedLoad| held.first_poll_due)
    }

    /// The first poll of `load` has ended; the windows to deliver it into, or none where the load is not under way.
    pub(crate) fn first_poll_ended(&mut self, load: &Arc<Load>) -> Option<HeldWindows> {
        let at: usize = self.place_of(load)?;
        self.under_way[at].first_poll_due = false;
        Some(self.windows_of_a_poll())
    }

    /// Whether the first poll of one that is under way is yet to end.
    fn holds_windows(&self) -> bool {
        self.under_way.iter().any(|held: &AwaitedLoad| held.first_poll_due)
    }

    /// The windows a poll delivers into: those held, let go of unless another first poll is due that holds them on.
    fn windows_of_a_poll(&mut self) -> HeldWindows {
        if self.holds_windows() { self.held.shared() } else { std::mem::take(&mut self.held) }
    }

    /// Has `slot` hold `windows` as well; given back where it awaits no first poll.
    pub(crate) fn hold(slot: &mut AwaitedLoadsSlot, windows: HeldWindows) -> HeldWindows {
        match slot.as_deref_mut().filter(|awaited: &&mut AwaitedLoads| awaited.holds_windows()) {
            Some(awaited) => {
                awaited.held.append(windows);
                HeldWindows::default()
            }
            None => windows,
        }
    }

    /// Whom the loads under way were brought by.
    pub(crate) fn owner_under_way(&self) -> LoadOwner {
        // Those after the first come from its code.
        self.under_way.first().map_or(LoadOwner::Outside, |first: &AwaitedLoad| first.owner)
    }

    /// The owner of the latest write.
    pub(crate) fn owner_of_the_latest(&self) -> LoadOwner {
        self.waiting.as_ref().map_or_else(|| self.owner_under_way(), |waiting: &AwaitedLoad| waiting.owner)
    }

    /// Whether what `slot` holds, if anything, came from the body that feeds the node.
    pub(crate) fn are_of_the_body(slot: &AwaitedLoadsSlot) -> bool {
        slot.as_deref().is_some_and(|awaited: &AwaitedLoads| awaited.owner_of_the_latest() != LoadOwner::Outside)
    }

    /// A newer block, of the current run `run`, gave the outputs `given_again` what it gave them last, so those loads are its
    /// own; returns the latest write that `slot` holds, if a body brought it and it is not among them (spec §4.7).
    pub(crate) fn block_came(
        slot: &mut AwaitedLoadsSlot,
        run: RunId,
        given_again: &[Option<u32>],
    ) -> Option<Arc<Load>> {
        if !AwaitedLoads::are_of_the_body(slot) {
            return None;
        }
        let awaited: &mut AwaitedLoads = slot.as_deref_mut()?;
        let goes_on: bool = awaited.goes_on(run, given_again);
        awaited.count_as_brought_by(run, goes_on);
        (!goes_on).then(|| awaited.the_latest().load.clone())
    }

    /// Has the loads that `run` brought count as brought by `next`, its node's run from now on.
    pub(crate) fn go_on_for(&mut self, run: RunId, next: RunId) {
        for held in self.under_way.iter_mut().chain(&mut self.waiting) {
            if held.owner == LoadOwner::Run(run) {
                held.owner = LoadOwner::Run(next);
            }
        }
    }

    /// The latest write of a body or of `load`; what its code handed over goes with it.
    fn the_latest(&self) -> &AwaitedLoad {
        self.waiting.as_ref().or(self.under_way.first()).expect("never empty")
    }

    /// Whether the latest write goes on past a newer block, which gave the outputs `given_again` what it gave them last: it
    /// was given again itself, or its run is the current one, `run`, and that of the load whose code handed it over was.
    fn goes_on(&self, run: RunId, given_again: &[Option<u32>]) -> bool {
        let latest: &AwaitedLoad = self.the_latest();
        let Load { output, given, .. }: &Load = &latest.load;
        given_again.contains(output) && *output == given.output
            || latest.owner == LoadOwner::Run(run) && given_again.contains(&given.output)
    }

    /// Has the latest write, a body's, count as brought by `run` from now on where it `goes_on`, or else as by the block
    /// before, as any load does that it left waiting (spec §4.7).
    fn count_as_brought_by(&mut self, run: RunId, goes_on: bool) {
        let latest: LoadOwner = if goes_on { LoadOwner::Run(run) } else { LoadOwner::BlockBefore };
        let overtaken: LoadOwner = if self.waiting.is_some() { LoadOwner::BlockBefore } else { latest };
        self.under_way.iter_mut().for_each(|held: &mut AwaitedLoad| held.owner = overtaken);
        self.waiting.iter_mut().for_each(|held: &mut AwaitedLoad| held.owner = latest);
    }

    /// Takes in the task of a load handed over: `slot` keeps it while the load waits.
    pub(crate) fn takes_in(slot: &mut AwaitedLoadsSlot, task: Box<LoadTask>) -> TaskTakenIn {
        let Some(awaited) = slot else { return TaskTakenIn::Dropped(task) };
        if awaited.is_under_way(task.load()) {
            return TaskTakenIn::Starts(task);
        }
        match awaited.waiting.as_mut().filter(|waiting: &&mut AwaitedLoad| task.is_of(&waiting.load)) {
            Some(waiting) => {
                waiting.task = Some(task);
                TaskTakenIn::Waits
            }
            None => TaskTakenIn::Dropped(task),
        }
    }

    /// `load`, under way in `slot`, `gave` its node something: a value drops what its code handed over before, and the
    /// load that waits takes the place of all once there is one, or once nothing is under way. None if it was dropped.
    pub(crate) fn gave(slot: &mut AwaitedLoadsSlot, load: &Arc<Load>, gave: LoadGave) -> Option<LoadStep> {
        let awaited: &mut AwaitedLoads = slot.as_mut()?;
        let at: usize = awaited.place_of(load)?;
        let mut step: LoadStep = LoadStep::default();
        if gave != LoadGave::NoValue {
            step.dropped.loads.extend(awaited.under_way.drain(at + 1..));
            // It has been let land: from now on it is as any other.
            awaited.protected = false;
        }
        // Its task holds it, so nothing drops here.
        let ended: Option<AwaitedLoad> = (gave != LoadGave::Item).then(|| awaited.under_way.remove(at));
        drop(ended);
        if (!awaited.protected || awaited.under_way.is_empty())
            && let Some(mut next) = awaited.waiting.take()
        {
            step.dropped.loads.extend(awaited.under_way.drain(..));
            step.next = next.task.take();
            awaited.under_way.push(next);
            awaited.protected = false;
        }
        step.dropped.held = awaited.windows_of_a_poll();
        if awaited.under_way.is_empty() {
            *slot = None;
        }
        Some(step)
    }
}

/// Loads a step dropped: once it holds no lock, the tasks of those under way are woken, and the futures of the others
/// drop, and the windows no load of the node holds any more go with the step's writes.
#[must_use = "a dropped load ends once its task is woken"]
#[derive(Default)]
pub(crate) struct DroppedLoads {
    loads: Vec<AwaitedLoad>,
    /// The one of its node's own value that a block was yet to hand over, where a later write took it out of that.
    unstarted: Option<Box<UnstartedLoad>>,
    held: HeldWindows,
}

impl DroppedLoads {
    /// These, and what `block`, held in place, was yet to hand its node's own value, which was written now (spec §3.6).
    pub(crate) fn with_the_unstarted_of(self, block: Option<&mut dyn BlockHeldInPlace>) -> DroppedLoads {
        let unstarted: Option<UnstartedLoad> =
            block.and_then(|block: &mut dyn BlockHeldInPlace| block.take_its_own_load());
        DroppedLoads { unstarted: unstarted.map(Box::new), ..self }
    }

    /// Those of `slot`, if it held any.
    pub(crate) fn of(slot: Option<Box<AwaitedLoads>>) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        if let Some(awaited) = slot {
            let AwaitedLoads { under_way, waiting, held, .. }: AwaitedLoads = *awaited;
            dropped.loads.extend(under_way);
            dropped.loads.extend(waiting);
            dropped.held = held;
        }
        dropped
    }

    #[inline]
    pub(crate) fn append(&mut self, other: DroppedLoads) {
        // Most steps drop none.
        if !other.is_empty() {
            debug_assert!(
                other.unstarted.is_none(),
                "lithia: a step that took a load out of a block dropped others apart"
            );
            self.loads.extend(other.loads);
            self.held.append(other.held);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.loads.is_empty() && self.unstarted.is_none() && self.held.is_empty()
    }

    /// Takes the windows out, for a step that brings nothing in the loads' place.
    pub(crate) fn take_windows(&mut self) -> HeldWindows {
        std::mem::take(&mut self.held)
    }

    /// Whether a run of a body brought any of them.
    pub(crate) fn any_of_a_run(&self) -> bool {
        self.loads.iter().any(|held: &AwaitedLoad| held.owner != LoadOwner::Outside)
    }

    /// Wakes the task of each, and records the windows in the current batch, or lets go of them at once; called with no
    /// lock held.
    #[inline]
    pub(crate) fn wake(self) {
        for AwaitedLoad { load, .. } in self.loads {
            load.wake();
        }
        if let Some(unstarted) = self.unstarted {
            // In the runtime of the emit that took its place.
            drops::drop_later(unstarted, None);
        }
        batch::record_held_windows(self.held);
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::graph::ids::Bits as _;

    /// Each of `loads`, by its place in it, that `slot` holds under way, then the one that waits.
    fn held(slot: &AwaitedLoadsSlot, loads: &[Arc<Load>]) -> (Vec<usize>, Option<usize>) {
        let place = |held: &AwaitedLoad| -> usize {
            loads.iter().position(|load: &Arc<Load>| Arc::ptr_eq(load, &held.load)).expect("one of them")
        };
        slot.as_deref().map_or_else(Default::default, |awaited: &AwaitedLoads| {
            (awaited.under_way.iter().map(place).collect(), awaited.waiting.as_ref().map(place))
        })
    }

    #[test]
    fn a_reruns_load_waits_for_one_that_took_over_and_every_other_load_takes_its_place() {
        let run = |id: u64| -> LoadOwner { LoadOwner::Run(RunId::from_bits(id)) };
        let outside: LoadOwner = LoadOwner::Outside;
        for (owners, left, protected) in [
            (&[run(1)][..], (0, None), false),
            (&[run(1), run(1)], (1, None), false),
            (&[run(1), run(2)], (1, None), true),
            // The newest waits, in the place of any that waited.
            (&[run(1), run(2), run(3)], (1, Some(2)), true),
            (&[run(1), run(2), run(3), run(4)], (1, Some(3)), true),
            // A later emit of the run stands in for its load, and is as protected.
            (&[run(1), run(2), run(2), run(3)], (2, Some(3)), true),
            (&[run(1), run(2), run(3), run(3)], (1, Some(3)), true),
            // One from outside is no rerun's, whichever it meets.
            (&[run(1), run(2), run(3), outside], (3, None), false),
            (&[outside, run(1)], (1, None), false),
            (&[outside, run(1), run(2)], (2, None), true),
            (&[outside, outside], (1, None), false),
        ] {
            let mut slot: AwaitedLoadsSlot = None;
            let loads: Vec<Arc<Load>> = owners.iter().map(|_: &LoadOwner| Load::new(None)).collect();
            let mut dropped: usize = 0;
            for (load, owner) in loads.iter().zip(owners) {
                dropped += AwaitedLoads::place(&mut slot, load.clone(), *owner).loads.len();
            }
            assert_eq!(held(&slot, &loads), (vec![left.0], left.1), "{owners:?}");
            assert_eq!(dropped + 1 + usize::from(left.1.is_some()), owners.len(), "each load is held or dropped");
            assert_eq!(slot.expect("a load was placed").protected, protected, "{owners:?}");
        }
    }

    #[test]
    fn a_newer_block_takes_over_the_loads_it_gives_again_and_leaves_the_others_to_the_one_before() {
        let run = |id: u64| -> LoadOwner { LoadOwner::Run(RunId::from_bits(id)) };
        let given: Arc<Load> = Load::new(Some(0));
        // One for the output whose load the newest block gives again, or gives no more, and one that the code of the load of
        // output 1 handed over there: `owners` before, by whom it counts as brought after, and whether it goes on.
        for (load, owner, given_again, after, goes_on) in [
            (given.clone(), run(2), &[Some(0)][..], run(2), true),
            (given.clone(), run(1), &[Some(0)], run(2), true),
            (given.clone(), LoadOwner::BlockBefore, &[Some(0)], run(2), true),
            (given.clone(), run(2), &[Some(1)], LoadOwner::BlockBefore, false),
            (Load::handed_over_by(&Load::new(Some(1)), Some(0)), run(2), &[Some(1)], run(2), true),
            (Load::handed_over_by(&Load::new(Some(1)), Some(0)), run(2), &[Some(0)], LoadOwner::BlockBefore, false),
            // That load was given no more by a block in between.
            (
                Load::handed_over_by(&Load::new(Some(1)), Some(0)),
                LoadOwner::BlockBefore,
                &[Some(1)],
                LoadOwner::BlockBefore,
                false,
            ),
            // One from outside is no block's.
            (given, LoadOwner::Outside, &[Some(0)], LoadOwner::Outside, true),
        ] {
            let mut slot: AwaitedLoadsSlot = None;
            let _: DroppedLoads = AwaitedLoads::place(&mut slot, load.clone(), owner);
            let given_no_more: Option<Arc<Load>> =
                AwaitedLoads::block_came(&mut slot, RunId::from_bits(2), given_again);
            let case: String = format!("{owner:?}, {given_again:?}");
            assert_eq!(given_no_more.is_none(), goes_on, "{case}");
            assert_eq!(slot.expect("a load was placed").owner_of_the_latest(), after, "{case}");
        }
    }

    #[test]
    fn what_a_loads_code_hands_over_stands_beside_it_and_goes_with_a_value_of_it() {
        let run = |id: u64| -> LoadOwner { LoadOwner::Run(RunId::from_bits(id)) };
        let loads: [Arc<Load>; 4] = std::array::from_fn(|_: usize| Load::new(None));
        let [first, second, third, last]: &[Arc<Load>; 4] = &loads;
        // The first load, what its code handed over, what that one's did, and the next run's, if it has started.
        let slot = |rerun: bool| -> AwaitedLoadsSlot {
            let mut slot: AwaitedLoadsSlot = None;
            if rerun {
                let _: DroppedLoads = AwaitedLoads::place(&mut slot, Load::new(None), run(1));
            }
            let _: DroppedLoads = AwaitedLoads::place(&mut slot, first.clone(), run(2));
            for (load, by) in [(second, first), (third, second)] {
                assert!(
                    AwaitedLoads::place_beside(&mut slot, by, load.clone()).is_some_and(|dropped| dropped.is_empty())
                );
            }
            if rerun {
                assert!(AwaitedLoads::place(&mut slot, last.clone(), run(3)).is_empty());
            }
            slot
        };
        use LoadGave::{Item, LastValue, NoValue};
        for (load, gave, left, left_beside_the_next_run) in [
            // An item drops what its own code handed over before, and no load whose code it stands in.
            (first, Item, (vec![0], None), (vec![3], None)),
            (second, Item, (vec![0, 1], None), (vec![3], None)),
            (second, LastValue, (vec![0], None), (vec![3], None)),
            (third, LastValue, (vec![0, 1], None), (vec![3], None)),
            // One that ends without a value leaves those its code handed over, and whatever is let land goes on.
            (first, NoValue, (vec![1, 2], None), (vec![1, 2], Some(3))),
            (third, NoValue, (vec![0, 1], None), (vec![0, 1], Some(3))),
        ] {
            for (rerun, left) in [(false, left), (true, left_beside_the_next_run)] {
                let mut slot: AwaitedLoadsSlot = slot(rerun);
                assert!(AwaitedLoads::gave(&mut slot, load, gave).is_some());
                assert_eq!(held(&slot, &loads), left, "a rerun: {rerun}");
                if gave != Item {
                    assert!(AwaitedLoads::gave(&mut slot, load, LastValue).is_none(), "it has ended");
                }
            }
        }
        // A later write of the body replaces them all.
        let mut slot: AwaitedLoadsSlot = slot(false);
        assert_eq!(AwaitedLoads::place(&mut slot, last.clone(), run(2)).loads.len(), 3);
        assert_eq!(held(&slot, &loads), (vec![3], None));
        // The code of one it dropped hands nothing over, whether another is held or none.
        for mut slot in [slot, None] {
            let before: (Vec<usize>, Option<usize>) = held(&slot, &loads);
            assert!(AwaitedLoads::place_beside(&mut slot, first, second.clone()).is_none());
            assert_eq!(held(&slot, &loads), before);
        }
    }
}
