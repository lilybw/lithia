// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loads: the values a node awaits, its own or an output's, which its body emitted or `load` brought from outside. The
//! node holds the load of its latest write, and beside it the one it lets land first, so that a node whose body reruns
//! faster than its loads finish still gets values (spec §3.6, §3.7, §8).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Waker;

use crate::NodeValue;
use crate::engine::graph::ids::RunId;
use crate::engine::graph::outputs::AnyValue;
#[cfg(feature = "test-util")]
use crate::engine::graph::scope::{HoldsNodesForNow, Scope};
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
}

/// The loads a node awaits: the one under way, and the one that waits for it to end.
pub(crate) struct AwaitedLoads {
    under_way: AwaitedLoad,
    /// It took over from a load that a rerun dropped, so it is let land: a newer run's load waits beside it.
    protected: bool,
    /// The newest run's load, the latest write, which starts once the protected one has landed or failed.
    waiting: Option<AwaitedLoad>,
}

/// What a node awaits, if anything: boxed, as most nodes never await a load.
pub(crate) type AwaitedLoadsSlot = Option<Box<AwaitedLoads>>;

impl AwaitedLoads {
    /// `load`, the latest write to the node, takes its place in `slot`; the loads it drops. The one place where a load
    /// replaces another.
    pub(crate) fn place(slot: &mut AwaitedLoadsSlot, load: Arc<Load>, owner: LoadOwner) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        let next: AwaitedLoad = AwaitedLoad { load, owner, task: None };
        let Some(awaited) = slot else {
            *slot = Some(Box::new(AwaitedLoads { under_way: next, protected: false, waiting: None }));
            return dropped;
        };
        let of_a_rerun: bool = matches!(
            (awaited.under_way.owner, owner),
            (LoadOwner::Run(earlier), LoadOwner::Run(run)) if earlier != run
        );
        if of_a_rerun && awaited.protected {
            // Of the runs that came meanwhile, the last one's load alone waits.
            dropped.add(awaited.waiting.replace(next));
            return dropped;
        }
        // A later emit of the same run stands in for the load it drops, protected as that was.
        awaited.protected = of_a_rerun || (awaited.protected && owner == awaited.under_way.owner);
        dropped.add(Some(std::mem::replace(&mut awaited.under_way, next)));
        dropped.add(awaited.waiting.take());
        dropped
    }

    /// Whether `load` is the one under way, whose value lands.
    pub(crate) fn is_under_way(&self, load: &Arc<Load>) -> bool {
        Arc::ptr_eq(&self.under_way.load, load)
    }

    /// The owner of the latest write.
    pub(crate) fn owner_of_the_latest(&self) -> LoadOwner {
        self.waiting.as_ref().unwrap_or(&self.under_way).owner
    }

    /// Takes in the task of a load handed over: it is given back to start if the load is under way, and kept while the
    /// load waits.
    pub(crate) fn takes_in(&mut self, task: Box<LoadTask>) -> Option<Box<LoadTask>> {
        if self.is_under_way(task.load()) {
            return Some(task);
        }
        if let Some(waiting) = self.waiting.as_mut().filter(|waiting: &&mut AwaitedLoad| task.is_of(&waiting.load)) {
            waiting.task = Some(task);
        }
        None
    }

    /// The load under way in `slot` has landed or failed: the one that waits is under way now, and its task starts, if it
    /// was taken in by now.
    pub(crate) fn under_way_ended(slot: &mut AwaitedLoadsSlot) -> Option<Box<LoadTask>> {
        let mut next: AwaitedLoad = slot.take()?.waiting?;
        let task: Option<Box<LoadTask>> = next.task.take();
        *slot = Some(Box::new(AwaitedLoads { under_way: next, protected: false, waiting: None }));
        task
    }

    /// Whom the load under way was brought by.
    pub(crate) fn owner_under_way(&self) -> LoadOwner {
        self.under_way.owner
    }
}

/// Loads a step dropped: once it holds no lock, the tasks of those under way are woken, and the futures of the others
/// drop.
#[must_use = "a dropped load ends once its task is woken"]
#[derive(Default)]
pub(crate) struct DroppedLoads(Vec<AwaitedLoad>);

impl DroppedLoads {
    fn add(&mut self, load: Option<AwaitedLoad>) {
        self.0.extend(load);
    }

    /// Those of `slot`, if it held any.
    pub(crate) fn of(slot: Option<Box<AwaitedLoads>>) -> DroppedLoads {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        if let Some(awaited) = slot {
            let AwaitedLoads { under_way, waiting, .. }: AwaitedLoads = *awaited;
            dropped.add(Some(under_way));
            dropped.add(waiting);
        }
        dropped
    }

    #[inline]
    pub(crate) fn append(&mut self, other: DroppedLoads) {
        // Most steps drop none.
        if !other.is_empty() {
            self.0.extend(other.0);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Wakes the task of each, called with no lock held.
    #[inline]
    pub(crate) fn wake(self) {
        for AwaitedLoad { load, .. } in self.0 {
            load.wake();
        }
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::graph::ids::Bits as _;

    /// Places a load for each of `owners`: those left, under way and waiting, by their order, and whether the first is
    /// protected.
    fn placed(owners: &[LoadOwner]) -> (usize, Option<usize>, bool) {
        let mut slot: AwaitedLoadsSlot = None;
        let loads: Vec<Arc<Load>> = owners.iter().map(|_: &LoadOwner| Load::new(None)).collect();
        let mut dropped: usize = 0;
        for (load, owner) in loads.iter().zip(owners) {
            dropped += AwaitedLoads::place(&mut slot, load.clone(), *owner).0.len();
        }
        let place = |held: &AwaitedLoad| -> Option<usize> {
            loads.iter().position(|load: &Arc<Load>| Arc::ptr_eq(load, &held.load))
        };
        let awaited: Box<AwaitedLoads> = slot.expect("a load was placed");
        let waiting: Option<usize> = awaited.waiting.as_ref().and_then(place);
        assert_eq!(dropped + 1 + usize::from(waiting.is_some()), owners.len(), "each load is held or dropped");
        (place(&awaited.under_way).expect("one placed"), waiting, awaited.protected)
    }

    #[test]
    fn a_reruns_load_waits_for_one_that_took_over_and_every_other_load_takes_its_place() {
        let run = |id: u64| -> LoadOwner { LoadOwner::Run(RunId::from_bits(id)) };
        let outside: LoadOwner = LoadOwner::Outside;
        for (owners, left) in [
            (&[run(1)][..], (0, None, false)),
            (&[run(1), run(1)], (1, None, false)),
            (&[run(1), run(2)], (1, None, true)),
            // The newest waits, in the place of any that waited.
            (&[run(1), run(2), run(3)], (1, Some(2), true)),
            (&[run(1), run(2), run(3), run(4)], (1, Some(3), true)),
            // A later emit of the run stands in for its load, and is as protected.
            (&[run(1), run(2), run(2), run(3)], (2, Some(3), true)),
            (&[run(1), run(2), run(3), run(3)], (1, Some(3), true)),
            // One from outside is no rerun's, whichever it meets.
            (&[run(1), run(2), run(3), outside], (3, None, false)),
            (&[outside, run(1)], (1, None, false)),
            (&[outside, run(1), run(2)], (2, None, true)),
            (&[outside, outside], (1, None, false)),
        ] {
            assert_eq!(placed(owners), left, "{owners:?}");
        }
    }
}
