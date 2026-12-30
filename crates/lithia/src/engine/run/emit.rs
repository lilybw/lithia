// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body's emits: each name of an `emit { … }` a write of its own, to the node's value or to an output, committed when
//! it is made; and the writes of what a load gave, which land the same way (spec §3.6, §3.7 rule 2, §6.1).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::options::Equals;
use crate::engine::graph::async_block::BlockHeldInPlace;
use crate::engine::graph::ids::{NodeId, RunId, Stamp, next_node_id};
use crate::engine::graph::keyed::CapturedComparisonInputs;
use crate::engine::graph::landing::{Comparison, Displaced, DisplacedOwn, RunComparator, compare, land, stamp_version};
use crate::engine::graph::load::{DroppedLoads, Load, LoadGave, LoadOwner, LoadStep, ValueOnceThere};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::{AnyOutput, AnyValue, OutputCells};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::engine::run::control::RunControl;
use crate::engine::run::load::{LoadTask, UnstartedLoad};
use crate::engine::sync::MutexGuard;
use crate::engine::value_cell::ValueCell;
use crate::{Failure, NodeValue, Site};

/// A run of a body, which each `emit` written in the body names: bound by the body as it starts (spec §3.6).
/// `let run: RunOfBody = run_of_this_body(); emit_value(run, value);`
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct RunOfBody {
    /// The node, or an id of its own for a source node's creation run, which runs before its node has one.
    node: NodeId,
    run: RunId,
    pub(crate) site: &'static Site,
}

impl RunOfBody {
    /// The run `run` of `node`.
    pub(crate) fn of(node: &dyn AnyNode, run: &RunControl) -> RunOfBody {
        RunOfBody { node: node.identity().id, run: run.id(), site: node.identity().site }
    }

    /// The run which makes a source node at `site`, before the node exists.
    pub(crate) fn that_makes_a_node(site: &'static Site) -> RunOfBody {
        RunOfBody { node: next_node_id(), run: RunId::NONE, site }
    }

    /// Whether this is the run `other` names.
    fn is(self, other: RunOfBody) -> bool {
        self.node == other.node && self.run == other.run
    }
}

/// Where the emits of a body being polled or called go; an emit takes a copy before any comparator runs.
#[derive(Clone)]
enum EmitTarget {
    /// A run of a node: each emit commits to it, unless the run was superseded; those of its own value are compared by
    /// `own_value`, the run's comparator, or by the node's where the code of `load` emits it (spec §3.6).
    Run { node: NodeRef, run: Arc<RunControl>, own_value: Option<RunComparator>, load: Option<Arc<Load>> },
    /// A source host-node's body run at its creation, before the node exists: emits land in its outputs' cells, and
    /// those of its own value in `own`, where the body emits it.
    Creation { outputs: OutputCells, own: Option<Arc<dyn AnyOutput>> },
}

/// The emits of one body: the run they must name, where they go, and how many closures that may not write the thread was
/// inside as the body started, as a source host-node made in such a closure may emit (spec §6.1).
struct DirectedEmits {
    run: RunOfBody,
    target: EmitTarget,
    closures: u32,
    /// What the expression the body returns last evaluated is made of, for the load it may give (spec §4.7).
    returned_made_of: Option<CapturedComparisonInputs>,
    polled: PolledEmits,
}

/// What one poll or call of a body emitted.
#[derive(Default)]
pub(crate) struct PolledEmits {
    /// Whether it emitted at all, whether or not a value changed (spec §7.3 item 4).
    pub(crate) emitted: bool,
    /// The newest stamp its emits took, or none.
    pub(crate) newest: Stamp,
    /// The values it handed over, whose tasks start once the poll has ended (spec §3.6).
    pub(crate) loads: Vec<UnstartedLoad>,
    /// The tasks of loads that waited for one whose code emitted here, to start once the poll has ended.
    pub(crate) next: Vec<LoadTask>,
}

crate::engine::sync::thread_local! {
    /// Where the bodies being polled on this thread that may emit do, innermost last.
    static TARGETS: RefCell<Vec<DirectedEmits>> = const { RefCell::new(Vec::new()) };
}

/// Calls `f` with the body polled or called here whose emits are directed, if any.
fn with_innermost<R>(f: impl FnOnce(&mut DirectedEmits) -> R) -> Option<R> {
    TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().last_mut().map(f))
}

/// Directs a body's emits while it is polled or called; a body run inside another's, as a source host-node's creation
/// run is, has its own.
#[must_use = "emits are directed only while the sink lives"]
pub(crate) struct EmitCollector(PhantomData<*const ()>);

impl EmitCollector {
    /// Directs to `node` the emits of its run `run`, which name it as `written_in`; those of its own value are compared by
    /// `own_value`.
    pub(crate) fn run(
        node: NodeRef,
        run: Arc<RunControl>,
        written_in: RunOfBody,
        own_value: Option<RunComparator>,
    ) -> EmitCollector {
        EmitCollector::enter(written_in, EmitTarget::Run { node, run, own_value, load: None })
    }

    /// Directs to `node` the emits in the code of `load`, which its run `run` handed over.
    pub(crate) fn load(node: NodeRef, run: Arc<RunControl>, written_in: RunOfBody, load: Arc<Load>) -> EmitCollector {
        EmitCollector::enter(written_in, EmitTarget::Run { node, run, own_value: None, load: Some(load) })
    }

    /// Directs the emits of the creation run of a source node made at `site` to its outputs' cells, `outputs`, and those
    /// of its own value, where its body emits it, to `own`.
    pub(crate) fn creation(
        site: &'static Site,
        outputs: OutputCells,
        own: Option<Arc<dyn AnyOutput>>,
    ) -> EmitCollector {
        EmitCollector::enter(RunOfBody::that_makes_a_node(site), EmitTarget::Creation { outputs, own })
    }

    fn enter(run: RunOfBody, target: EmitTarget) -> EmitCollector {
        let closures: u32 = crate::engine::context::closure_depth();
        let entered: DirectedEmits =
            DirectedEmits { run, target, closures, returned_made_of: None, polled: PolledEmits::default() };
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().push(entered));
        EmitCollector(PhantomData)
    }

    /// What the body emitted since its emits were directed here.
    pub(crate) fn finish(self) -> PolledEmits {
        with_innermost(|body: &mut DirectedEmits| std::mem::take(&mut body.polled)).unwrap_or_default()
    }
}

impl Drop for EmitCollector {
    fn drop(&mut self) {
        let left: Option<DirectedEmits> =
            TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().pop());
        drop(left);
    }
}

/// The run of the body being polled or called, for the emits written in it.
#[doc(hidden)]
pub fn run_of_this_body() -> RunOfBody {
    match with_innermost(|body: &mut DirectedEmits| body.run) {
        Some(run) => run,
        None => unreachable!("lithia: a body that emits is polled with its emits directed"),
    }
}

/// Notes that what the body called here is about to return is `made_of` these inputs (spec §4.7).
#[doc(hidden)]
pub fn returned_value_made_of(made_of: CapturedComparisonInputs) {
    let before: Option<CapturedComparisonInputs> =
        with_innermost(|body: &mut DirectedEmits| body.returned_made_of.replace(made_of)).flatten();
    drop(before);
}

/// What `returned_value_made_of` noted last for the body called here, if it did.
pub(crate) fn take_returned_made_of() -> Option<CapturedComparisonInputs> {
    with_innermost(|body: &mut DirectedEmits| body.returned_made_of.take()).flatten()
}

/// Where the emits of the run `written_in` go; panics unless it is polled here, outside every closure that may not write.
#[track_caller]
fn directed(written_in: RunOfBody) -> EmitTarget {
    let directed: Option<Result<(EmitTarget, u32), RunOfBody>> = with_innermost(|body: &mut DirectedEmits| {
        if !body.run.is(written_in) {
            return Err(body.run);
        }
        body.polled.emitted = true;
        Ok((body.target.clone(), body.closures))
    });
    let (target, outside): (EmitTarget, u32) = match directed {
        Some(Ok(directed)) => directed,
        Some(Err(polled)) => refuse_carried(written_in, Some(polled)),
        None => refuse_carried(written_in, None),
    };
    // An emit takes its node's write lock, as a write does, so a closure its body entered may not emit; one the
    // node was made in may, as its creation run takes no lock (spec §6.1).
    crate::engine::context::assert_no_closure_since(outside, "`emit`");
    target
}

/// Panics for an emit written in the body whose run is `written_in` that ran while `polled`, if any, was the innermost
/// body polled here with its emits directed: it is that run's write, and no other's (spec §3.6).
#[cold]
#[inline(never)]
#[track_caller]
fn refuse_carried(written_in: RunOfBody, polled: Option<RunOfBody>) -> ! {
    // A body that emits nothing directs no emits, and is known by its run's frame.
    let elsewhere = || -> Option<&'static Site> {
        crate::engine::context::creating_run()
            .and_then(|run: Arc<RunControl>| Some(run.node.upgrade()?.identity().site))
    };
    let ran: String = match (polled, polled.map(|polled: RunOfBody| polled.site).or_else(elsewhere)) {
        (Some(polled), _) if polled.node == written_in.node => "in a later run of it".to_string(),
        (_, Some(site)) => format!("inside the body at {site}"),
        (_, None) => "outside any body".to_string(),
    };
    panic!(
        "lithia: an `emit` written in the body at {} ran {ran}; it is a write by the run of the body it is written in",
        written_in.site
    )
}

/// The cell of the output at `output`, or that of the node's own value, before the node exists.
fn cell_at_creation(outputs: &OutputCells, own: Option<Arc<dyn AnyOutput>>, output: Option<u32>) -> Arc<dyn AnyOutput> {
    match (output, own) {
        (Some(index), _) => outputs[index as usize].clone(),
        (None, Some(own)) => own,
        (None, None) => unreachable!("lithia: a body emits its node's value, undeclared"),
    }
}

/// Writes `value` to the output at `output`, or to the node's own value, for the run `written_in`, which is polled here:
/// visible at once, and refused once that run is superseded (spec §3.6, §6.1).
#[track_caller]
pub(crate) fn emit(written_in: RunOfBody, output: Option<u32>, value: AnyValue) {
    match directed(written_in) {
        EmitTarget::Run { node, run, own_value, load } => {
            let write: Write<'_> = Write { by: WrittenBy::of_an_emit(&run, load.as_ref(), output), output };
            if let Some(Written { landed, next, .. }) = write_value(&node, &write, value, own_value) {
                with_innermost(|body: &mut DirectedEmits| {
                    body.polled.newest = body.polled.newest.max(landed.unwrap_or_default());
                    body.polled.next.extend(next.map(|task: Box<LoadTask>| *task));
                });
            }
        }
        // Before the node exists, so no reader can see it yet and no stamp is due.
        EmitTarget::Creation { outputs, own } => {
            let cell: Arc<dyn AnyOutput> = cell_at_creation(&outputs, own, output);
            let differs: bool = cell.differs_any(&value);
            // Its load has no task yet: the body's end finds it no longer awaited.
            cell.visible_state().value_is_there().wake();
            let left: Option<AnyValue> = if differs { cell.land_any(value, &|| Stamp::NONE).1 } else { Some(value) };
            if let Some(left) = left {
                cell.drop_displaced(left, None);
            }
        }
    }
}

/// Hands `value`, `made_of` what a keyed node compares it by, to the output at `output`, or to the own value, of the run
/// `written_in`: it drops what the node awaited there, but for the load whose code hands it over (spec §3.6, §4.7).
#[track_caller]
pub(crate) fn hand(
    written_in: RunOfBody,
    output: Option<u32>,
    value: ValueOnceThere,
    made_of: Option<CapturedComparisonInputs>,
) {
    let target: EmitTarget = directed(written_in);
    let load: Arc<Load> = match &target {
        EmitTarget::Run { load: Some(by), .. } => Load::handed_over_by(by, output),
        EmitTarget::Run { load: None, .. } | EmitTarget::Creation { .. } => Load::new(output),
    };
    // The loads it drops, once it is awaited.
    let mut awaited: Option<DroppedLoads> = None;
    match target {
        EmitTarget::Run { node, run, load: by, .. } => {
            let write: Write<'_> = Write { by: WrittenBy::of_an_emit(&run, by.as_ref(), output), output };
            let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
            node.while_run_is_current(write.run(), output, &mut |block: Option<&mut dyn BlockHeldInPlace>| {
                let visible: &VisibleState = node.visible_state_of(output);
                // The run it lands for, or it doesn't.
                let owner: LoadOwner = LoadOwner::Run(node.scheduling().current_run.load(Ordering::SeqCst));
                awaited = write.with_outputs_following(node.as_node(), || match write.by {
                    WrittenBy::CodeOfLoad(by) => visible.await_load_beside(by, load.clone()),
                    WrittenBy::Run(_) | WrittenBy::CodeOfLoadElsewhere(..) | WrittenBy::Load(_) => {
                        let block: Option<&mut dyn BlockHeldInPlace> = write.takes_the_load_out_of(block);
                        let awaits =
                            || -> DroppedLoads { visible.await_load(load.clone(), owner).with_the_unstarted_of(block) };
                        write.lands_or_is_noted(node.as_node()).then(awaits)
                    }
                });
            });
        }
        EmitTarget::Creation { outputs, own } => {
            // The block's run is its node's first (`BodyPart::RUN_AT_CREATION`).
            let owner: LoadOwner = LoadOwner::Run(RunId::FIRST);
            awaited = Some(cell_at_creation(&outputs, own, output).visible_state().await_load(load.clone(), owner));
        }
    }
    // One of a superseded run or a dropped load is refused, as any emit of it is, and `value` drops here.
    if let Some(dropped) = awaited {
        dropped.wake();
        with_innermost(|body: &mut DirectedEmits| {
            body.polled.loads.push(UnstartedLoad { load, written_in, value, made_of });
        });
    }
}

/// One write to an output of a node, or to the node itself.
pub(crate) struct Write<'a> {
    pub(crate) by: WrittenBy<'a>,
    pub(crate) output: Option<u32>,
}

/// What a write that is not one from outside comes of, which says whether it still lands.
#[derive(Clone, Copy)]
pub(crate) enum WrittenBy<'a> {
    /// A run's item, while the run is its node's current one (spec §7.3 item 4).
    Run(&'a RunControl),
    /// What a load gave, while its node awaits it: its run may be over (spec §3.6).
    Load(&'a Arc<Load>),
    /// What a load's own code emitted to the node it is for: an item of the load, which goes on (spec §3.6).
    CodeOfLoad(&'a Arc<Load>),
    /// What a load's own code emitted to another output: an item of the run that handed the load over, or of one that gave
    /// it again, while that is its node's current one and awaits the load still (spec §3.6, §4.7).
    CodeOfLoadElsewhere(&'a RunControl, &'a Arc<Load>),
}

impl<'a> WrittenBy<'a> {
    /// Whose write an emit to `output` is: that of `run`, or of the code of `load`, which `run` handed over.
    fn of_an_emit(run: &'a RunControl, load: Option<&'a Arc<Load>>, output: Option<u32>) -> WrittenBy<'a> {
        match load {
            Some(load) if load.output == output => WrittenBy::CodeOfLoad(load),
            Some(load) => WrittenBy::CodeOfLoadElsewhere(run, load),
            None => WrittenBy::Run(run),
        }
    }
}

impl Write<'_> {
    /// The run it lands for, if it lands for one.
    fn run(&self) -> Option<&RunControl> {
        match self.by {
            WrittenBy::Run(run) => Some(run),
            WrittenBy::Load(_) | WrittenBy::CodeOfLoad(_) | WrittenBy::CodeOfLoadElsewhere(..) => None,
        }
    }

    /// Whether it still lands: neither superseded nor by a dropped load, nor for an output that was disposed (spec §3.6,
    /// §10.5).
    pub(crate) fn lands(&self, node: &dyn AnyNode) -> bool {
        let visible: &VisibleState = node.visible_state_of(self.output);
        !visible.is_ghost()
            && match self.by {
                WrittenBy::Run(run) => node.is_current(run),
                WrittenBy::Load(load) | WrittenBy::CodeOfLoad(load) => visible.awaits(load),
                WrittenBy::CodeOfLoadElsewhere(run, load) => {
                    // A block that never started may have left the load to the run of the next, which didn't emit it.
                    let current: RunId = node.scheduling().current_run.load(Ordering::SeqCst);
                    (run.id() != current || !run.is_cancelled())
                        && !node.visible_state().is_ghost()
                        && node.visible_state_of(load.output).awaits_from(load, LoadOwner::Run(current))
                }
            }
    }

    /// Whether it still lands, with the block of its node held in place. An emit refused of the code of a load under way is
    /// noted on the load that a body gave, which starts anew once a block gives it again (spec §4.7).
    fn lands_or_is_noted(&self, node: &dyn AnyNode) -> bool {
        let lands: bool = self.lands(node);
        if let WrittenBy::CodeOfLoadElsewhere(_, load) = self.by
            && !lands
            && node.visible_state_of(load.output).awaits(load)
        {
            load.given.note_a_refused_emit();
        }
        lands
    }

    /// Whether it still lands, asked before its value is compared: that of the code of a load beside whatever replaces the
    /// block of its node, which has the load go on for the next run.
    fn lands_before_it_is_compared(&self, node: &dyn AnyNode) -> bool {
        match self.by {
            WrittenBy::Run(_) | WrittenBy::Load(_) | WrittenBy::CodeOfLoad(_) => self.lands(node),
            WrittenBy::CodeOfLoadElsewhere(..) => {
                let mut lands: bool = false;
                node.while_run_is_current(None, self.output, &mut |_: Option<&mut dyn BlockHeldInPlace>| {
                    lands = self.lands_or_is_noted(node);
                });
                lands
            }
        }
    }

    /// Gives it its effect on the state, if it still lands, then calls `act` with that before anything takes its place; under
    /// the node's write lock.
    fn while_it_lands(&self, node: &dyn AnyNode, effect: StateEffect, act: &mut dyn FnMut(EffectOnState)) {
        let mut effect: Option<StateEffect> = Some(effect);
        node.while_run_is_current(self.run(), self.output, &mut |block: Option<&mut dyn BlockHeldInPlace>| {
            if let Some(effect) = effect.take().and_then(|effect: StateEffect| self.takes_effect(node, block, effect)) {
                act(effect);
            }
        });
    }

    /// `block`, held in place, where it is for the node's own value: a load that the block has yet to hand that is an
    /// earlier write (spec §3.6).
    fn takes_the_load_out_of<'b>(
        &self,
        block: Option<&'b mut dyn BlockHeldInPlace>,
    ) -> Option<&'b mut dyn BlockHeldInPlace> {
        block.filter(|_: &&'b mut dyn BlockHeldInPlace| self.output.is_none())
    }

    /// Gives it its `effect` on the state, with the node's `block` held in place; none where its load was dropped since, as
    /// a run's end does without the node's write lock.
    fn takes_effect(
        &self,
        node: &dyn AnyNode,
        block: Option<&mut dyn BlockHeldInPlace>,
        effect: StateEffect,
    ) -> Option<EffectOnState> {
        let visible: &VisibleState = node.visible_state_of(self.output);
        let state: EndedOrBegun = match &effect {
            StateEffect::Fails(_) => EndedOrBegun::Failure,
            StateEffect::Value | StateEffect::NoValue => ends_with_a_value(visible),
        };
        let value_is_there = || -> EffectOnState {
            let dropped: DroppedLoads = self.with_outputs_following(node, || visible.value_is_there());
            let dropped: DroppedLoads = dropped.with_the_unstarted_of(self.takes_the_load_out_of(block));
            EffectOnState { state, dropped, next: None }
        };
        let (load, gave): (&Arc<Load>, LoadGave) = match (self.by, &effect) {
            (WrittenBy::CodeOfLoadElsewhere(..), _) => {
                // A derived node's run starts under the scheduling lock: the own value lands before it, or no more, and
                // ends no wait of that run. A block's is held in place already.
                let _no_run_starts: Option<SchedulingLockGuard<'_>> =
                    (self.output.is_none() && node.is_derived()).then(|| node.scheduling().lock());
                return self.lands_or_is_noted(node).then(value_is_there);
            }
            (WrittenBy::Run(_), _) => return Some(value_is_there()),
            (WrittenBy::CodeOfLoad(load), _) => (load, LoadGave::Item),
            (WrittenBy::Load(load), StateEffect::NoValue | StateEffect::Fails(_)) => (load, LoadGave::NoValue),
            (WrittenBy::Load(load), StateEffect::Value) => (load, LoadGave::LastValue),
        };
        let failure: Option<Failure> = match effect {
            StateEffect::Fails(failure) => Some(failure),
            StateEffect::Value | StateEffect::NoValue => None,
        };
        // The node's own value waits for the item of a later run, where an output may be given none.
        let overtaken = |run: RunId| -> bool {
            self.output.is_none() && run != node.scheduling().current_run.load(Ordering::SeqCst)
        };
        let LoadStep { dropped, next }: LoadStep =
            self.with_outputs_following(node, || visible.load_gave(load, gave, failure, overtaken))?;
        Some(EffectOnState { state, dropped, next })
    }

    /// Makes `change` to the state of what it is for; where that is `node` itself, its outputs follow (spec §9.2).
    fn with_outputs_following<Changed>(&self, node: &dyn AnyNode, change: impl FnOnce() -> Changed) -> Changed {
        if self.output.is_none() { node.with_outputs_following(change) } else { change() }
    }

    /// Ends the node's wait for a load that gave no value, if it still awaited it: with `failure`, or as a run that ends
    /// without an item (spec §3.6, §9.1).
    pub(crate) fn ends_without_value(&self, node: &dyn AnyNode, failure: Option<Failure>) -> Option<Written> {
        let mut written: Option<(Written, DroppedLoads)> = None;
        {
            let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
            let effect: StateEffect = failure.map_or(StateEffect::NoValue, StateEffect::Fails);
            self.while_it_lands(node, effect, &mut |EffectOnState { state, next, dropped }: EffectOnState| {
                written = Some((Written { state, next, ..Written::default() }, dropped));
            });
        }
        let (written, dropped): (Written, DroppedLoads) = written?;
        dropped.wake();
        Some(written)
    }
}

/// What a write is to do to the state of what it is for.
enum StateEffect {
    /// Its value is there: a success.
    Value,
    /// A load ended, and gave none.
    NoValue,
    Fails(Failure),
}

/// What a write does to the state of what it is for.
struct EffectOnState {
    state: EndedOrBegun,
    /// The loads it drops.
    dropped: DroppedLoads,
    /// The task of the load that waited for its own to end.
    next: Option<Box<LoadTask>>,
}

/// What of a node's state a write ended or began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum EndedOrBegun {
    #[default]
    Nothing,
    /// A wait, which concerns those who read the state.
    Wait,
    /// A failure, which every child looks at, whatever it reads, as its resilience says (spec §9.2).
    Failure,
}

/// What a value written to what shows `visible` ends.
pub(crate) fn ends_with_a_value(visible: &VisibleState) -> EndedOrBegun {
    match visible.phase() {
        shown if shown & phase::ERRORED != 0 => EndedOrBegun::Failure,
        shown if shown & phase::PENDING != 0 => EndedOrBegun::Wait,
        _ => EndedOrBegun::Nothing,
    }
}

/// What a write that landed did: its stamp, where it changed the value, and what of the state it ended or began.
#[derive(Default)]
pub(crate) struct Written {
    pub(crate) landed: Option<Stamp>,
    /// The parts of the value it changed, for a node a crate gives parts.
    pub(crate) parts: SubNodeSet,
    pub(crate) state: EndedOrBegun,
    /// The task of the load that waited for this value, to start once the write is delivered.
    pub(crate) next: Option<Box<LoadTask>>,
}

impl Written {
    /// A write that changed no value.
    pub(crate) fn of_the_state(state: EndedOrBegun) -> Written {
        Written { state, ..Written::default() }
    }

    /// The sub-nodes of `output`, or of the node itself, that it changed, in ascending order (spec §7.6).
    pub(crate) fn sub_nodes(&self, output: Option<u32>) -> SubNodesChanged {
        let mut changed: SubNodesChanged = SubNodesChanged::none();
        if self.landed.is_some() {
            changed = self.parts.iter().fold(changed.with(SubNode::value_of(output)), SubNodesChanged::with);
        }
        match self.state {
            EndedOrBegun::Nothing => changed,
            EndedOrBegun::Wait => changed.with(SubNode::state_of(output)),
            EndedOrBegun::Failure => changed.with(SubNode::state_of(output)).with(SubNode::error_of(output)),
        }
    }
}

/// Compares `item`, then lands it, as one write under `node`'s write lock; `None`, landing nothing, if `write` no longer
/// lands before or after the comparison, as once a keyed refresh replaced its block (spec §7.3 item 4, §8).
fn write_item<Item, Compared, Landed>(
    node: &dyn AnyNode,
    write: &Write<'_>,
    item: &mut Option<Item>,
    compare: impl FnOnce(&Item) -> Compared,
    land: impl FnOnce(Item, Compared, EffectOnState) -> Landed,
) -> Option<Landed> {
    let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
    if !write.lands_before_it_is_compared(node) {
        return None;
    }
    // Comparators are the user's code: they run with the write lock alone held.
    let mut compared_and_land = Some((compare(item.as_ref()?), land));
    let mut landed: Option<Landed> = None;
    write.while_it_lands(node, StateEffect::Value, &mut |effect: EffectOnState| {
        if let Some((item, (compared, land))) = item.take().zip(compared_and_land.take()) {
            landed = Some(land(item, compared, effect));
        }
    });
    landed
}

/// What a write displaced, dropped once the write lock is released: an output's value, or all a node's own did.
enum LeftBehind {
    Output(Option<AnyValue>, DroppedLoads),
    Own(DisplacedOwn, DroppedLoads),
}

/// Writes `value` as `write` says, the node's own compared by `equals` or else by the node's comparator; what it did, or
/// `None` where it was refused (spec §3.6, §6.4).
pub(crate) fn write_value(
    node: &NodeRef,
    write: &Write<'_>,
    value: AnyValue,
    equals: Option<RunComparator>,
) -> Option<Written> {
    let runtime: Option<&tokio::runtime::Handle> = node.identity().runtime();
    let mut item: Option<AnyValue> = Some(value);
    let written: Option<(Written, LeftBehind)> = match write.output {
        Some(index) => {
            let cell: &Arc<dyn AnyOutput> = &node.outputs()[index as usize];
            write_item(
                node.as_node(),
                write,
                &mut item,
                |value: &AnyValue| -> bool { cell.differs_any(value) },
                |value: AnyValue, differs: bool, EffectOnState { state, dropped, next }: EffectOnState| {
                    let (landed, left): (Option<Stamp>, Option<AnyValue>) = if differs {
                        let stamp = || -> Stamp { stamp_version(node.as_node(), &[SubNode::part_at(index)]) };
                        let (stamp, previous): (Stamp, Option<AnyValue>) = cell.land_any(value, &stamp);
                        (Some(stamp), previous)
                    } else {
                        (None, Some(value))
                    };
                    (Written { landed, state, next, ..Written::default() }, LeftBehind::Output(left, dropped))
                },
            )
        }
        None => {
            // Kept until the write lock is released: it may be the last copy, where a refresh replaces it meanwhile.
            let equals: RunComparator = equals.unwrap_or_else(|| node.own_comparator());
            write_item(
                node.as_node(),
                write,
                &mut item,
                |value: &AnyValue| -> Comparison { node.compare_own(value, &equals) },
                |value: AnyValue, comparison: Comparison, EffectOnState { state, dropped, next }: EffectOnState| {
                    let (landed, displaced): (Option<Stamp>, DisplacedOwn) = node.land_own(value, comparison);
                    (Written { landed, state, next, ..Written::default() }, LeftBehind::Own(displaced, dropped))
                },
            )
        }
    };
    let Some((written, left)) = written else {
        // Refused, so nothing took it.
        crate::engine::lifetime::drops::drop_later(item, runtime);
        return None;
    };
    // Its streams are woken with no lock of the node held (spec §11.4 step 1).
    match (left, write.output.map(|index: u32| &node.outputs()[index as usize])) {
        (LeftBehind::Output(value, dropped), Some(cell)) => {
            if let Some(value) = value {
                cell.drop_displaced(value, runtime);
            }
            dropped.wake();
            if written.landed.is_some() {
                cell.notify();
            }
        }
        (LeftBehind::Own(displaced, dropped), _) => {
            if written.landed.is_some() {
                node.visible_state().notify_changes();
            }
            displaced(runtime);
            dropped.wake();
        }
        (LeftBehind::Output(..), None) => unreachable!("lithia: an output's value left by a write of a node's own"),
    }
    Some(written)
}

/// Writes the value a body returned, its run's last item: `emit { node: value }` as the body's last act, compared by
/// `equals`, without the box an emit written in the body makes; the stamp it took, or none (spec §3.6, §6.4).
pub(crate) fn returned<K: NodeValue>(
    node: &NodeRef,
    cell: &ValueCell<K>,
    run: &RunControl,
    value: K,
    equals: Option<&Equals<K>>,
) -> Stamp {
    let write: Write<'_> = Write { by: WrittenBy::Run(run), output: None };
    let mut displaced: Displaced<K> = Displaced::default();
    let mut item: Option<K> = Some(value);
    let landed: Option<Option<Stamp>> = write_item(
        &**node,
        &write,
        &mut item,
        |value: &K| -> Comparison { compare(node.as_node(), cell, None, value, equals) },
        |value: K, comparison: Comparison, effect: EffectOnState| -> Option<Stamp> {
            displaced.dropped_loads = effect.dropped;
            land(node.as_node(), cell, value, comparison, &mut displaced).map(|(stamp, _): (Stamp, SubNodeSet)| stamp)
        },
    );
    match landed {
        // Refused: dropped, as what a commit displaces is, once the write lock is released.
        None => displaced.discarded = item,
        // Its streams are woken with no lock of the node held (spec §11.4 step 1).
        Some(Some(_)) => node.visible_state().notify_changes(),
        Some(None) => {}
    }
    displaced.release(node.identity().runtime());
    landed.flatten().unwrap_or(Stamp::NONE)
}
