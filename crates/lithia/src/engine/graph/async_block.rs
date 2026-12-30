// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! An async source's body, the block that feeds it: one record behind one lock, which a write, a keyed refresh and
//! disposal replace whole (spec §4.2, §7.3 item 5, §7.4, §8).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::NodeValue;
use crate::api::options::Equals;
use crate::engine::graph::ids::{AtomicBitsCell, RunId};
use crate::engine::graph::keyed::LoadGiven;
use crate::engine::graph::load::{DroppedLoads, GivenLoad, Load, LoadOwner};
use crate::engine::graph::node::{AnyNode, BoxFut};
use crate::engine::graph::parts::{
    BodyPart, PartPresent, ReplacedCode, StartedCode, StartedRun, WriteTargets, adopt_into,
};
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindows};
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::run::load::UnstartedLoad;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::engine::value_cell::ValueCell;

/// The body of `node!(async { … })`: the value, and its block and comparator behind one lock (spec §8).
// In the order written, as every body is: a typed handle reads the value in place.
#[repr(C)]
pub(crate) struct AsyncBlock<K: NodeValue> {
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    value: ValueCell<K>,
    in_place: Mutex<BlockAndComparator<K>>,
}

/// What an async source runs and compares with, behind one lock (spec §11.4 step 1).
pub(crate) struct BlockAndComparator<K: NodeValue> {
    block: CurrentBlock<K>,
    /// Empty without `equals`; a reclaiming creation replaces it (spec §10.1, Keyed nodes).
    equals: Option<Equals<K>>,
}

/// The block in place, or none after a write or a disposal, and all that is kept for it. It is one run, which its
/// node's `current_run` names from when it is brought: `BlockAndComparator::replace` alone moves either.
pub(crate) struct CurrentBlock<K: NodeValue> {
    /// Its code until the run that starts it takes it: a block runs once.
    code: Option<BlockCode<K>>,
    /// Propagation windows whose writes by its node's lineage it leaves alone: it was refused there, and reruns (spec
    /// §7.4).
    left_alone: PropagationWindows,
    /// The lease of its `move` captures, ended once it stops for good (spec §4.2).
    lease: Option<SharedLease>,
}

/// The code of a source node's block (spec §3.6, §8).
pub(crate) enum BlockCode<K: NodeValue> {
    /// An async block that emits: its future gives its run's last item, or none.
    Async(BoxFut<Option<K>>),
    /// The loads that its run hands over: those of a block that ran in the call which made its node, or the one of a
    /// value given as a future, an async block that emits nothing among them (spec §3.1, §3.6).
    HandsOver(Vec<UnstartedLoad>),
}

impl<K: NodeValue> CurrentBlock<K> {
    /// A block that has yet to start, whose `move` captures `lease` counts.
    pub(crate) fn brought(code: BlockCode<K>, lease: Option<SharedLease>) -> CurrentBlock<K> {
        CurrentBlock { code: Some(code), left_alone: Vec::new(), lease }
    }

    /// A block that ran as its node was made, and whose run hands `loads` over.
    pub(crate) fn that_hands_over(loads: Vec<UnstartedLoad>) -> CurrentBlock<K> {
        CurrentBlock::brought(BlockCode::HandsOver(loads), None)
    }
}

/// A source node's block, held in place, whatever the type of its value.
pub(crate) trait BlockHeldInPlace {
    /// Takes the load for the own value of its node that it was yet to hand over.
    fn take_its_own_load(&mut self) -> Option<UnstartedLoad>;
}

impl<K: NodeValue> BlockHeldInPlace for BlockAndComparator<K> {
    fn take_its_own_load(&mut self) -> Option<UnstartedLoad> {
        let Some(BlockCode::HandsOver(loads)) = &mut self.block.code else { return None };
        loads.extract_if(.., |load: &mut UnstartedLoad| load.load.output.is_none()).next()
    }
}

/// What a newer block came to beside the loads of the one before (spec §4.7).
#[derive(Default)]
pub(crate) struct NewerBlockCame {
    /// The outputs, or the own value, whose loads it gave again, which go on as its own.
    pub(crate) given_again: Vec<Option<u32>>,
    pub(crate) own_load_ended: Option<EndedLoad>,
}

/// The load of a node's own value that a newer block ended, to drop once no lock is held.
pub(crate) struct EndedLoad {
    /// Those the node awaited, if it was handed over.
    pub(crate) awaited: DroppedLoads,
    /// It, if its block was yet to start.
    pub(crate) unstarted: Option<UnstartedLoad>,
    /// Whether a block gave it, rather than the code of an output's load.
    pub(crate) was_given: bool,
}

/// No block, as a write or a disposal leaves.
impl<K: NodeValue> Default for CurrentBlock<K> {
    fn default() -> CurrentBlock<K> {
        CurrentBlock { code: None, left_alone: Vec::new(), lease: None }
    }
}

impl<K: NodeValue> ReplacedCode for CurrentBlock<K> {
    type Dropped = BlockCode<K>;

    fn stop(self) -> Option<BlockCode<K>> {
        // What it moved out counts from now on, though its run may be in a poll still.
        if let Some(lease) = self.lease {
            lease.end();
        }
        self.code
    }

    fn begins_pending(&self) -> bool {
        match &self.code {
            Some(BlockCode::Async { .. }) => true,
            Some(BlockCode::HandsOver(loads)) => loads.iter().any(|load: &UnstartedLoad| load.load.output.is_none()),
            None => false,
        }
    }

    fn take_loads_given(&mut self) -> Vec<LoadGiven> {
        match &mut self.code {
            Some(BlockCode::HandsOver(loads)) => UnstartedLoad::take_what_each_is_made_of(loads),
            Some(BlockCode::Async(_)) | None => Vec::new(),
        }
    }
}

impl<K: NodeValue> BlockAndComparator<K> {
    /// Puts `next` in the place of the block, and moves the node's run id, `current_run`, to it; returns what it
    /// replaced, to stop once no lock is held.
    #[must_use = "a replaced block is stopped once no lock is held"]
    pub(crate) fn replace(&mut self, current_run: &AtomicBitsCell<RunId>, next: CurrentBlock<K>) -> CurrentBlock<K> {
        current_run.advance(Ordering::SeqCst);
        std::mem::replace(&mut self.block, next)
    }

    /// Has the block in place start, with its own, the loads that `replaced` handed to outputs of `node` and never started,
    /// and those for its own value where `own_goes_on` (spec §3.6, §3.7 rule 4).
    pub(crate) fn take_over_loads(&mut self, node: &dyn AnyNode, replaced: &mut CurrentBlock<K>, own_goes_on: bool) {
        let Some(BlockCode::HandsOver(loads)) = &mut replaced.code else { return };
        let goes_on = |load: &mut UnstartedLoad| -> bool {
            (load.load.output.is_some() || own_goes_on) && !node.visible_state_of(load.load.output).is_ghost()
        };
        let mut taken_over: Vec<UnstartedLoad> = loads.extract_if(.., goes_on).collect();
        if taken_over.is_empty() {
            return;
        }
        match &mut self.block.code {
            Some(BlockCode::HandsOver(own)) => own.append(&mut taken_over),
            // As a write leaves it, or a refresh whose block has yet to run.
            None => self.block.code = Some(BlockCode::HandsOver(taken_over)),
            Some(BlockCode::Async(_)) => {
                unreachable!("lithia: a block that ran as it was made, replaced by an async one")
            }
        }
    }
}

impl<K: NodeValue> AsyncBlock<K> {
    /// The block in place and the comparator: whoever holds them keeps the block, and the node's run id, as they are.
    pub(crate) fn lock(&self) -> MutexGuard<'_, BlockAndComparator<K>> {
        self.in_place.lock()
    }

    /// The loads that the block in place, which never starts, was to hand over.
    pub(crate) fn take_unstarted_loads(&self) -> Vec<UnstartedLoad> {
        match self.lock().block.code.take() {
            Some(BlockCode::HandsOver(loads)) => loads,
            Some(BlockCode::Async(_)) | None => Vec::new(),
        }
    }

    /// A newer block of `node` ran as it was made, whose loads `made_of_the_same` are made of what the last ones were: they
    /// go on as its own, but for one whose code had an emit refused; the own one ends unless it `gives_its_own` (spec §4.7).
    pub(crate) fn a_newer_block_came(
        &self,
        node: &dyn AnyNode,
        made_of_the_same: &[Arc<GivenLoad>],
        gives_its_own: bool,
    ) -> NewerBlockCame {
        // Beside a start, which hands over the own value's load, a write from outside, and an emit of a load's code. What
        // the code of a load that doesn't go on emits elsewhere lands no more.
        let mut in_place: MutexGuard<'_, BlockAndComparator<K>> = self.lock();
        let given_again: Vec<Option<u32>> = made_of_the_same
            .iter()
            .filter(|load: &&Arc<GivenLoad>| !load.had_an_emit_refused())
            .map(|load: &Arc<GivenLoad>| load.output)
            .collect();
        let run: RunId = node.scheduling().current_run.load(Ordering::SeqCst);
        for output in node.outputs() {
            let ended: Option<DroppedLoads> = output.visible_state().block_came(run, &given_again, |_: &Load| false);
            debug_assert!(ended.is_none(), "lithia: a newer block ended an output's load");
        }
        // What stands in its place drops it, but for one that the code of an output's load handed over: that block may
        // give what it did last, which writes nothing.
        let mut was_given: bool = true;
        let ends_with_it = |load: &Load| -> bool {
            was_given = load.given.output.is_none();
            !gives_its_own || !was_given
        };
        let awaited: Option<DroppedLoads> = node.visible_state().block_came(run, &given_again, ends_with_it);
        let unstarted: Option<UnstartedLoad> = if gives_its_own { None } else { in_place.take_its_own_load() };
        let own_load_ended: Option<EndedLoad> = (awaited.is_some() || unstarted.is_some()).then(|| EndedLoad {
            awaited: awaited.unwrap_or_default(),
            unstarted,
            was_given,
        });
        NewerBlockCame { given_again, own_load_ended }
    }

    /// Puts `code` in the place of the block. Where that hands loads over, those that the block before left its node and the
    /// outputs go on as its own, or `a_newer_block_came` had them count as others (spec §4.7, §8).
    pub(crate) fn replace_beside(
        &self,
        node: &dyn AnyNode,
        code: CurrentBlock<K>,
        dropped: &mut DroppedLoads,
    ) -> CurrentBlock<K> {
        let mut in_place: MutexGuard<'_, BlockAndComparator<K>> = self.lock();
        // With the block, before the next one can start and hand over a load of its own; the node shows what it did
        // until that block decides, and what its outputs await goes on (spec §4.7, §7.3 item 4, §8).
        let own_goes_on: bool = match &code.code {
            Some(BlockCode::HandsOver(loads)) => {
                let own_goes_on: bool = loads.iter().all(|load: &UnstartedLoad| load.load.output.is_some());
                if !own_goes_on {
                    dropped.append(node.visible_state().drop_every_load());
                }
                own_goes_on
            }
            // It says what it gives once it runs; until then a load from outside is the latest write.
            Some(BlockCode::Async(_)) | None => {
                dropped.append(node.visible_state().drop_loads_of_the_body());
                false
            }
        };
        let before: RunId = node.scheduling().current_run.load(Ordering::SeqCst);
        let mut replaced: CurrentBlock<K> = in_place.replace(&node.scheduling().current_run, code);
        if let Some(BlockCode::HandsOver(loads)) = &in_place.block.code {
            let run: RunId = node.scheduling().current_run.load(Ordering::SeqCst);
            node.loads_go_on_for(before, run);
            // An output awaits its load from here on, as a write to it leaves the block in place, and drops the load.
            let owner: LoadOwner = LoadOwner::Run(run);
            for load in loads.iter().filter(|load: &&UnstartedLoad| load.load.output.is_some()) {
                dropped.append(node.visible_state_of(load.load.output).await_load(load.load.clone(), owner));
            }
        }
        in_place.take_over_loads(node, &mut replaced, own_goes_on);
        replaced
    }

    /// Whether the block in place has yet to start.
    pub(crate) fn is_unstarted(&self) -> bool {
        self.lock().block.code.is_some()
    }

    /// Has the block that was refused in `window` leave alone what its lineage wrote there; false if it is no longer
    /// in place, as `current_run` is not `refused`, or has started: it then has no rerun (spec §7.4).
    pub(crate) fn leave_alone(
        &self,
        current_run: &AtomicBitsCell<RunId>,
        refused: RunId,
        window: &Arc<PropagationWindow>,
    ) -> bool {
        let mut held: MutexGuard<'_, BlockAndComparator<K>> = self.lock();
        let has_rerun: bool = held.block.code.is_some() && current_run.load(Ordering::SeqCst) == refused;
        if has_rerun {
            held.block.left_alone.push(window.clone());
        }
        has_rerun
    }
}

impl<K: NodeValue> BodyPart for AsyncBlock<K> {
    type Value = K;
    type Code = CurrentBlock<K>;
    const HAS_BODY: bool = true;
    const RUN_AT_CREATION: RunId = RunId::FIRST;
    const VALUE_OFFSET: usize = std::mem::offset_of!(Self, value);
    type WriteTargets = PartPresent<WriteTargets>;

    #[inline]
    fn new(value: K, code: CurrentBlock<K>, equals: Option<Equals<K>>) -> Self {
        AsyncBlock {
            value: ValueCell::new(Some(value)),
            in_place: Mutex::new(BlockAndComparator { block: code, equals }),
        }
    }

    fn start(&self, node: &dyn AnyNode) -> Option<StartedRun<K>> {
        let mut held: MutexGuard<'_, BlockAndComparator<K>> = self.lock();
        let code: StartedCode<K> = StartedCode::Block(held.block.code.take()?);
        let left_alone: PropagationWindows = std::mem::take(&mut held.block.left_alone);
        let id: RunId = node.scheduling().current_run.load(Ordering::SeqCst);
        let started: StartedRun<K> = StartedRun { id, code, equals: held.equals.clone(), left_alone };
        // `Pending` before a write or a refresh can replace the block: the write's success then clears it (spec §7.3
        // item 5).
        node.block_begins();
        if let StartedCode::Block(BlockCode::HandsOver(loads)) = &started.code
            && let Some(own) = loads.iter().find(|load: &&UnstartedLoad| load.load.output.is_none())
        {
            // A write before this start took the block's place, or this load out of it: the load is the latest.
            let dropped: DroppedLoads = node.visible_state().await_load(own.load.clone(), LoadOwner::Run(started.id));
            // But for a disposal under way, which refuses it.
            debug_assert!(
                dropped.is_empty() || node.visible_state().is_ghost(),
                "lithia: a block starts beside a load of its node"
            );
        }
        Some(started)
    }

    #[inline]
    fn value(&self) -> &ValueCell<K> {
        &self.value
    }

    fn comparator(&self) -> Option<Equals<K>> {
        self.lock().equals.clone()
    }

    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        adopt_into(&mut self.lock().equals, equals)
    }

    fn replace_code(&self, node: &dyn AnyNode, code: CurrentBlock<K>, dropped: &mut DroppedLoads) -> CurrentBlock<K> {
        self.replace_beside(node, code, dropped)
    }

    #[inline]
    fn async_block(&self) -> Option<&AsyncBlock<K>> {
        Some(self)
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, CurrentBlock<K>) {
        let held: &mut BlockAndComparator<K> = self.in_place.get_mut();
        (held.equals.take(), std::mem::take(&mut held.block))
    }
}
