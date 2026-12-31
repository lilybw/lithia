// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loads: the values a node awaits, its own or an output's, which its body emitted or `load` brought from outside. The
//! node holds the load of its latest write, and beside it the one it lets land first, so that a node whose body reruns
//! faster than its loads finish still gets values (spec §3.6, §3.7, §8).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Waker;

use smallvec::SmallVec;

use crate::NodeValue;
use crate::engine::graph::ids::RunId;
use crate::engine::graph::outputs::AnyValue;
#[cfg(feature = "test-util")]
use crate::engine::graph::scope::{HoldsNodesForNow, Scope};
use crate::engine::protocol::batch;
use crate::engine::protocol::first_poll::HeldWindows;
use crate::engine::run::load::LoadTask;
use crate::engine::sync::{Mutex, MutexGuard};

/// A value a node awaits, once it is there; none where it turns out to be no value, as `()` is for a node that emits.
pub(crate) type ValueOnceThere = Pin<Box<dyn Future<Output = Option<AnyValue>> + Send>>;

/// What `future` gives, as its load awaits it.
pub(crate) fn once_there<T: NodeValue>(future: impl Future<Output = T> + Send + 'static) -> ValueOnceThere {
    Box::pin(async move { Some(Arc::new(future.await) as AnyValue) })
}

/// A load, shared by the node that awaits it and the task that polls it.
pub(crate) struct Load {
    /// The output it is for, by its index; none for the node's own value.
    pub(crate) output: Option<u32>,
    waker: Mutex<Option<Waker>>,
    /// The scope it was made in, and what holds nodes of it from when the load is dropped until its last reference goes,
    /// which its task holds beside its future; `lithia::testing::live_nodes` alone reads it.
    #[cfg(feature = "test-util")]
    stopped: (Arc<Scope>, Mutex<Option<HoldsNodesForNow>>),
}

impl Load {
    pub(crate) fn new(output: Option<u32>) -> Arc<Load> {
        Arc::new(Load {
            output,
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

    /// Its node awaits it no more: wakes its task, which ends as it finds so; called with no lock held.
    fn stop(&self) {
        #[cfg(feature = "test-util")]
        {
            let (scope, held): &(Arc<Scope>, Mutex<Option<HoldsNodesForNow>>) = &self.stopped;
            *held.lock() = Some(HoldsNodesForNow::of(scope));
        }
        self.wake();
    }

    /// Wakes its task, if that was polled before; called with no lock held.
    pub(crate) fn wake(&self) {
        let waker: Option<Waker> = self.waker.lock().clone();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Who brought a load, which decides what drops it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadOwner {
    /// A run of the node's body, which emitted it.
    Run(RunId),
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

    /// `load`, the latest write to the node, takes its place in `slot`, whose windows then wait for it; the loads it
    /// drops.
    pub(crate) fn place(slot: &mut AwaitedLoadsSlot, load: Arc<Load>, owner: LoadOwner) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        let next: AwaitedLoad = AwaitedLoad { load, owner, task: None, first_poll_due: true };
        let Some(awaited) = slot else {
            *slot = Some(AwaitedLoads::of(next));
            return dropped;
        };
        let of_a_rerun: bool = matches!(
            (awaited.owner_under_way(), owner),
            (LoadOwner::Run(earlier), LoadOwner::Run(run)) if earlier != run
        );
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
        Some(DroppedLoads { loads, held: HeldWindows::default() })
    }

    /// Each load under way.
    pub(crate) fn every_load_under_way(&self) -> impl Iterator<Item = &Arc<Load>> {
        self.under_way.iter().map(|held: &AwaitedLoad| &held.load)
    }

    /// Whether a load is awaited besides `landing`, and besides those of runs after `run`, if given.
    pub(crate) fn any_besides(&self, landing: Option<&Arc<Load>>, run: Option<RunId>) -> bool {
        let of_a_later_run = |owner: LoadOwner| match (owner, run) {
            (LoadOwner::Run(later), Some(run)) => later > run,
            _ => false,
        };
        self.under_way.iter().chain(&self.waiting).any(|held: &AwaitedLoad| {
            !landing.is_some_and(|landing: &Arc<Load>| Arc::ptr_eq(&held.load, landing)) && !of_a_later_run(held.owner)
        })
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
    held: HeldWindows,
}

impl DroppedLoads {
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
            self.loads.extend(other.loads);
            self.held.append(other.held);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.loads.is_empty() && self.held.is_empty()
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
            load.stop();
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
