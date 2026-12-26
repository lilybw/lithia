// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body's emits: each name of an `emit { … }` a write of its own, to the node's value or to an output, committed when
//! it is made; and the writes of what a load gave, which land the same way (spec §3.6, §3.7 rule 2, §6.1).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::options::Equals;
use crate::engine::graph::ids::{NodeId, RunId, Stamp, next_node_id};
use crate::engine::graph::landing::{
    CommitOrigin, Comparison, Displaced, DisplacedOwn, RunComparator, compare, land, stamp_version,
};
use crate::engine::graph::load::{DroppedLoads, Load, LoadOwner, ValueOnceThere};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::{AnyOutput, AnyValue, OutputCells};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::engine::run::control::RunControl;
use crate::engine::run::load::UnstartedLoad;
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

    /// Whether this is the run `other` names.
    fn is(self, other: RunOfBody) -> bool {
        self.node == other.node && self.run == other.run
    }
}

/// Where the emits of a body being polled or called go; an emit takes a copy before any comparator runs.
#[derive(Clone)]
enum EmitTarget {
    /// A run of a node: each emit commits to it, unless the run was superseded; those of its own value are compared by
    /// `own_value`, the run's comparator, or by the node's where a load emits it (spec §3.6).
    Run { node: NodeRef, run: Arc<RunControl>, own_value: Option<RunComparator> },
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
    /// `own_value`, or by the node's comparator.
    pub(crate) fn run(
        node: NodeRef,
        run: Arc<RunControl>,
        written_in: RunOfBody,
        own_value: Option<RunComparator>,
    ) -> EmitCollector {
        EmitCollector::enter(written_in, EmitTarget::Run { node, run, own_value })
    }

    /// Directs the emits of the creation run of a source node made at `site` to its outputs' cells, `outputs`, and those
    /// of its own value, where its body emits it, to `own`.
    pub(crate) fn creation(
        site: &'static Site,
        outputs: OutputCells,
        own: Option<Arc<dyn AnyOutput>>,
    ) -> EmitCollector {
        let named: RunOfBody = RunOfBody { node: next_node_id(), run: RunId::NONE, site };
        EmitCollector::enter(named, EmitTarget::Creation { outputs, own })
    }

    fn enter(run: RunOfBody, target: EmitTarget) -> EmitCollector {
        let closures: u32 = crate::engine::context::closure_depth();
        let entered: DirectedEmits = DirectedEmits { run, target, closures, polled: PolledEmits::default() };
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
        EmitTarget::Run { node, run, own_value } => {
            let write: Write<'_> = Write { run: Some(&run), arrived: None, output };
            let written: Option<Written> = write_value(&node, &write, value, own_value);
            if let Some(stamp) = written.and_then(|written: Written| written.landed) {
                with_innermost(|body: &mut DirectedEmits| body.polled.newest = body.polled.newest.max(stamp));
            }
        }
        // Before the node exists, so no reader can see it yet and no stamp is due.
        EmitTarget::Creation { outputs, own } => {
            let cell: Arc<dyn AnyOutput> = cell_at_creation(&outputs, own, output);
            let differs: bool = cell.differs_any(&value);
            // Its load has no task yet: the body's end finds it no longer awaited.
            let _: Option<Arc<Load>> = cell.visible_state().value_is_there();
            let left: Option<AnyValue> = if differs { cell.land_any(value, &|| Stamp::NONE).1 } else { Some(value) };
            if let Some(left) = left {
                cell.drop_displaced(left, None);
            }
        }
    }
}

/// Hands `value` to the output at `output`, or to the node's own value, of the run `written_in`: a write the node awaits
/// while the body goes on, which drops what it awaited before (spec §3.6).
#[track_caller]
pub(crate) fn hand(written_in: RunOfBody, output: Option<u32>, value: ValueOnceThere) {
    let load: Arc<Load> = Load::new(output, LoadOwner::Body);
    let mut dropped: DroppedLoads = DroppedLoads::default();
    let mut awaited: bool = false;
    match directed(written_in) {
        EmitTarget::Run { node, run, .. } => {
            let write: Write<'_> = Write { run: Some(&run), arrived: None, output };
            let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
            write.while_it_lands(node.as_node(), &mut || {
                dropped.add(node.visible_state_of(output).await_load(load.clone()));
                awaited = true;
            });
        }
        EmitTarget::Creation { outputs, own } => {
            dropped.add(cell_at_creation(&outputs, own, output).visible_state().await_load(load.clone()));
            awaited = true;
        }
    }
    dropped.wake();
    // One of a superseded run is refused, as any emit of it is, and `value` drops here.
    if awaited {
        with_innermost(|body: &mut DirectedEmits| {
            body.polled.loads.push(UnstartedLoad { load, written_in, value });
        });
    }
}

/// One write to an output of a node, or to the node itself: an item of `run`, or what the load `arrived` gave.
pub(crate) struct Write<'a> {
    /// The run it is an item of; none for a load brought from outside.
    pub(crate) run: Option<&'a RunControl>,
    pub(crate) arrived: Option<&'a Arc<Load>>,
    pub(crate) output: Option<u32>,
}

impl Write<'_> {
    /// Whether it still lands: its run is the node's current one, and the node still awaits its load, if it has one
    /// (spec §7.3 item 4).
    pub(crate) fn lands(&self, node: &dyn AnyNode) -> bool {
        let current: bool = match self.run {
            Some(run) => node.is_current(run),
            None => !node.visible_state().is_ghost(),
        };
        current && self.is_awaited(node)
    }

    fn is_awaited(&self, node: &dyn AnyNode) -> bool {
        self.arrived.is_none_or(|load: &Arc<Load>| node.visible_state_of(self.output).awaits(load))
    }

    /// Calls `act` if it still lands, and keeps it so meanwhile; under the node's write lock.
    fn while_it_lands(&self, node: &dyn AnyNode, act: &mut dyn FnMut()) {
        node.while_run_is_current(self.run, &mut || {
            if self.is_awaited(node) {
                act();
            }
        });
    }

    /// Fails the node of the load that `arrived` with `failure`; whether it still awaited it (spec §9.1).
    pub(crate) fn fail(&self, node: &dyn AnyNode, failure: Failure) -> bool {
        let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
        let mut failure: Option<Failure> = Some(failure);
        self.while_it_lands(node, &mut || {
            if let Some(failure) = failure.take() {
                node.visible_state_of(self.output).load_failed(failure);
            }
        });
        failure.is_none()
    }

    /// Ends the wait for a load that `arrived` with no value, as a run that ends without an item (spec §3.6).
    pub(crate) fn end_without_value(&self, node: &dyn AnyNode) {
        let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
        self.while_it_lands(node, &mut || {
            let _: Option<Arc<Load>> = node.visible_state_of(self.output).value_is_there();
        });
    }
}

/// What a write that landed did: its stamp, where it changed the value, and whether it ended a wait or a failure.
#[derive(Default)]
pub(crate) struct Written {
    pub(crate) landed: Option<Stamp>,
    /// The parts of the value it changed, for a node a crate gives parts.
    pub(crate) parts: SubNodeSet,
    pub(crate) state: bool,
}

impl Written {
    /// A write that changed the state alone.
    pub(crate) fn state_alone() -> Written {
        Written { state: true, ..Written::default() }
    }

    /// The sub-nodes of `output`, or of the node itself, that it changed, in ascending order (spec §7.6).
    pub(crate) fn sub_nodes(&self, output: Option<u32>) -> SubNodesChanged {
        let mut changed: SubNodesChanged = SubNodesChanged::none();
        if self.landed.is_some() {
            changed = self.parts.iter().fold(changed.with(SubNode::value_of(output)), SubNodesChanged::with);
        }
        if self.state { changed.with(SubNode::state_of(output)).with(SubNode::error_of(output)) } else { changed }
    }
}

/// Compares `item`, then lands it, as one write under `node`'s write lock; `None`, landing nothing, if `write` no longer
/// lands before or after the comparison, as once a keyed refresh replaced its block (spec §7.3 item 4, §8).
fn write_item<Item, Compared, Landed>(
    node: &dyn AnyNode,
    write: &Write<'_>,
    item: &mut Option<Item>,
    compare: impl FnOnce(&Item) -> Compared,
    land: impl FnOnce(Item, Compared) -> Landed,
) -> Option<Landed> {
    let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
    if !write.lands(node) {
        return None;
    }
    // Comparators are the user's code: they run with the write lock alone held.
    let mut compared_and_land = Some((compare(item.as_ref()?), land));
    let mut landed: Option<Landed> = None;
    write.while_it_lands(node, &mut || {
        if let Some((item, (compared, land))) = item.take().zip(compared_and_land.take()) {
            landed = Some(land(item, compared));
        }
    });
    landed
}

/// What a write displaced, dropped once the write lock is released: an output's value, or all a node's own did.
enum LeftBehind {
    Output(Option<AnyValue>, DroppedLoads),
    Own(DisplacedOwn),
}

/// Whether `visible` shows a wait or a failure, which the next value ends.
pub(crate) fn shows_with_next(visible: &VisibleState) -> bool {
    visible.phase() & (phase::PENDING | phase::FAILED | phase::ERRORED) != 0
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
                |value: AnyValue, differs: bool| {
                    let state: bool = shows_with_next(cell.visible_state());
                    let mut dropped: DroppedLoads = DroppedLoads::default();
                    dropped.add(cell.visible_state().value_is_there());
                    let (landed, left): (Option<Stamp>, Option<AnyValue>) = if differs {
                        let stamp = || -> Stamp { stamp_version(node.as_node(), &[SubNode::part_at(index)]) };
                        let (stamp, previous): (Stamp, Option<AnyValue>) = cell.land_any(value, &stamp);
                        (Some(stamp), previous)
                    } else {
                        (None, Some(value))
                    };
                    (Written { landed, state, ..Written::default() }, LeftBehind::Output(left, dropped))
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
                |value: AnyValue, comparison: Comparison| {
                    let state: bool = shows_with_next(node.visible_state());
                    let (landed, displaced): (Option<Stamp>, DisplacedOwn) = node.land_own(value, comparison);
                    (Written { landed, state, ..Written::default() }, LeftBehind::Own(displaced))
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
        (LeftBehind::Own(displaced), _) => {
            if written.landed.is_some() {
                node.visible_state().notify_changes();
            }
            displaced(runtime);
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
    let write: Write<'_> = Write { run: Some(run), arrived: None, output: None };
    let mut displaced: Displaced<K> = Displaced::default();
    let mut item: Option<K> = Some(value);
    let landed: Option<Option<Stamp>> = write_item(
        &**node,
        &write,
        &mut item,
        |value: &K| -> Comparison { compare(node.as_node(), cell, None, value, equals) },
        |value: K, comparison: Comparison| -> Option<Stamp> {
            land(node.as_node(), cell, value, comparison, CommitOrigin::Item, &mut displaced)
                .map(|(stamp, _): (Stamp, SubNodeSet)| stamp)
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
