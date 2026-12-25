// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body's emits: each `emit { … }` a write of the values it names, the node's own and its outputs', together,
//! committed when it is made (spec §3.6, §3.7 rule 2, §6.1).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::NodeValue;
use crate::api::options::Equals;
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::landing::{
    CommitOrigin, Comparison, Displaced, DisplacedOwn, LandedOutputs, RunComparator, compare, land, land_outputs,
};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::{
    AnyOutput, AnyValue, DisplacedOutputs, Emit, Emits, EmitsThatDiffer, OutputCells, compare_together, land_together,
};
use crate::engine::graph::shape::{AskTheNode, NodeShape};
use crate::engine::graph::visible_state::phase;
use crate::engine::run::control::RunControl;
use crate::engine::sync::MutexGuard;
use crate::engine::value_cell::ValueCell;

/// Where the emits of a body being polled or called go; an emit takes a copy before any comparator runs.
#[derive(Clone)]
enum EmitTarget {
    /// A run of a node: each emit commits to it, unless the run was superseded.
    Run { node: NodeRef, run: Arc<RunControl>, own_value: OwnValueEmits },
    /// A source host-node's body run at its creation, before the node exists: emits land in its outputs' cells, and
    /// those of its own value in `own`, where the body emits it.
    Creation { outputs: OutputCells, own: Option<Arc<dyn AnyOutput>> },
}

/// Whether a body emits its node's own value, and what its run compares those emits by where it does (spec §3.6).
#[derive(Clone)]
pub(crate) enum OwnValueEmits {
    /// It emits none: an `emit` of `node` that reaches it is another body's.
    No,
    ComparedBy(RunComparator),
}

/// The panic of an emit of a node's own value inside the body of another node, which does not emit its own: a closure
/// of the one called in the other.
const ANOTHER_BODYS_NODE: &str = "lithia: `emit` of another body's node";

/// The emits of one body: where they go, and how many closures that may not write the thread was inside as the body
/// started, as a source host-node made in such a closure may emit (spec §6.1).
struct DirectedEmits {
    target: EmitTarget,
    closures: u32,
    /// Whether the body has emitted since its target was entered, whether or not a value changed.
    emitted: bool,
}

crate::engine::sync::thread_local! {
    /// Where the bodies being polled on this thread that may emit do, innermost last.
    static TARGETS: RefCell<Vec<DirectedEmits>> = const { RefCell::new(Vec::new()) };
}

/// Directs a body's emits while it is polled or called; a body run inside another's, as a source host-node's creation
/// run is, has its own.
#[must_use = "emits are directed only while the sink lives"]
pub(crate) struct EmitCollector(PhantomData<*const ()>);

impl EmitCollector {
    /// Directs the emits of a run of `node` to it; those of its own value as `own_value` says.
    pub(crate) fn run(node: NodeRef, run: Arc<RunControl>, own_value: OwnValueEmits) -> EmitCollector {
        EmitCollector::enter(EmitTarget::Run { node, run, own_value })
    }

    /// Directs the emits of a source host-node's creation run to its outputs' cells, `outputs`, and those of its own
    /// value, where its body emits it, to `own`.
    pub(crate) fn creation(outputs: OutputCells, own: Option<Arc<dyn AnyOutput>>) -> EmitCollector {
        EmitCollector::enter(EmitTarget::Creation { outputs, own })
    }

    fn enter(target: EmitTarget) -> EmitCollector {
        let entered: DirectedEmits =
            DirectedEmits { target, closures: crate::engine::context::closure_depth(), emitted: false };
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().push(entered));
        EmitCollector(PhantomData)
    }

    /// Whether the body has emitted since the sink was entered, whether or not a value changed (spec §7.3 item 4).
    pub(crate) fn emitted(&self) -> bool {
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
            targets.borrow().last().is_some_and(|body: &DirectedEmits| body.emitted)
        })
    }
}

impl Drop for EmitCollector {
    fn drop(&mut self) {
        let left: Option<DirectedEmits> =
            TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().pop());
        drop(left);
    }
}

/// Commits the values one `emit { … }` names, `own` the node's own, to the running node: a write, visible at once,
/// refused once its run is superseded (spec §3.6, §3.7 rule 2, §6.1).
#[track_caller]
pub(crate) fn emit(own: Option<AnyValue>, mut emits: Emits) {
    // An emit takes its node's write lock, as a write does, so a closure its body entered may not emit; one the
    // node was made in may, as its creation run takes no lock (spec §6.1).
    let outside: u32 = TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        targets.borrow().last().map_or(0, |body: &DirectedEmits| body.closures)
    });
    crate::engine::context::assert_no_closure_since(outside, "`emit`");
    let target: Option<EmitTarget> = TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        let mut targets: std::cell::RefMut<'_, Vec<DirectedEmits>> = targets.borrow_mut();
        let body: &mut DirectedEmits = targets.last_mut()?;
        body.emitted = true;
        Some(body.target.clone())
    });
    match target {
        Some(EmitTarget::Run { node, run, own_value }) => {
            let own: Option<(AnyValue, RunComparator)> = match (own, own_value) {
                (Some(value), OwnValueEmits::ComparedBy(equals)) => Some((value, equals)),
                (Some(_), OwnValueEmits::No) => panic!("{ANOTHER_BODYS_NODE}"),
                (None, _) => None,
            };
            commit(&node, &run, own, emits);
        }
        Some(EmitTarget::Creation { outputs, own: own_cell }) => {
            assert!(own.is_none() || own_cell.is_some(), "{ANOTHER_BODYS_NODE}");
            let own: Option<(AnyValue, Arc<dyn AnyOutput>)> = own.zip(own_cell);
            // Compared before any output lands, as they are with one another (spec §3.7 rule 2).
            let differs: bool =
                own.as_ref().is_some_and(|(value, cell): &(AnyValue, Arc<dyn AnyOutput>)| cell.differs_any(value));
            let outputs_differ: EmitsThatDiffer = compare_together(&outputs, &emits);
            let mut displaced: DisplacedOutputs = Vec::new();
            land_together(
                &outputs,
                &mut emits,
                outputs_differ,
                &mut displaced,
                |cell: &dyn AnyOutput, emit: Emit, displaced: &mut DisplacedOutputs| {
                    // Before the node exists, so no reader can see it yet and no stamp is due.
                    cell.land_any(emit.value, displaced, &|| Stamp::NONE);
                },
            );
            crate::engine::graph::outputs::release(&outputs, displaced, None);
            if let Some((value, cell)) = own {
                let mut displaced: DisplacedOutputs = Vec::new();
                if differs {
                    cell.land_any(value, &mut displaced, &|| Stamp::NONE);
                } else {
                    displaced.push((0, value));
                }
                // The cell's index is 0, as a node's own value is no output's.
                crate::engine::graph::outputs::release(std::slice::from_ref(&cell), displaced, None);
            }
        }
        None => panic!("lithia: `emit` works only in the body of a node!, while a run of it polls it"),
    }
}

/// Whether `run` is still its node's current run, whose items land: asked under the node's write lock, which a write
/// and a disposal hold, and under its code's lock, which a keyed refresh holds (spec §7.3 item 4, §8, §10.5).
fn is_current(node: &dyn AnyNode, run: &RunControl) -> bool {
    !run.is_cancelled()
        && node.scheduling().current_run.load(std::sync::atomic::Ordering::SeqCst) == run.id()
        && !node.visible_state().is_ghost()
}

/// Makes one write of `items` of `run` to `node`: `compare` runs their comparators and `land` lands them, both under
/// the node's write lock and `land` under its code's lock too. Neither runs once the run is no longer its node's
/// current one, so a superseded run's items are discarded, and so are a block's that a keyed refresh replaced while
/// they were compared; `None` then, with the items left to the caller (spec §7.3 item 4, §8).
#[inline(always)]
fn write_items<Items, Compared, Landed>(
    node: &dyn AnyNode,
    hold_code: impl FnOnce(&mut dyn FnMut()),
    run: &RunControl,
    items: &mut Items,
    compare: impl FnOnce(&Items) -> Compared,
    land: impl FnOnce(&mut Items, Compared) -> Landed,
) -> Option<Landed> {
    let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
    if !is_current(node, run) {
        return None;
    }
    // Comparators are the user's code: they run with the write lock alone held.
    let mut compared_and_land = Some((compare(items), land));
    let mut landed: Option<Landed> = None;
    hold_code(&mut || {
        if is_current(node, run)
            && let Some((compared, land)) = compared_and_land.take()
        {
            landed = Some(land(items, compared));
        }
    });
    landed
}

/// Commits `own`, with the comparator it is compared by, and `emits` of `run` to `node` as one write, unless the run
/// was superseded (spec §3.6, §3.7 rule 2).
fn commit(node: &NodeRef, run: &RunControl, own: Option<(AnyValue, RunComparator)>, emits: Emits) {
    let (own, equals): (Option<AnyValue>, Option<RunComparator>) = own.unzip();
    let mut items: (Option<AnyValue>, Emits) = (own, emits);
    let mut left: DisplacedOutputs = Vec::new();
    let mut landed_own: Option<(bool, DisplacedOwn)> = None;
    let landed: Option<LandedOutputs> = write_items(
        &**node,
        |land: &mut dyn FnMut()| node.while_code_is_held(land),
        run,
        &mut items,
        // Compared before any lands, the own value and the outputs with one another, so a comparator that panics
        // leaves every value as it was (spec §3.7 rule 2).
        |(own, emits): &(Option<AnyValue>, Emits)| -> (Option<Comparison>, EmitsThatDiffer) {
            let own: Option<Comparison> = own
                .as_ref()
                .zip(equals.as_ref())
                .map(|(value, equals): (&AnyValue, &RunComparator)| node.compare_own(value, equals));
            (own, compare_together(node.outputs(), emits))
        },
        |(own, emits): &mut (Option<AnyValue>, Emits), (comparison, differs): (Option<Comparison>, EmitsThatDiffer)| {
            let landed: LandedOutputs = land_outputs(node.as_node(), emits, differs, &mut left);
            if landed.newest.is_some() {
                run.note_stamp(landed.newest);
            }
            landed_own = own
                .take()
                .zip(comparison)
                .map(|(value, comparison): (AnyValue, Comparison)| node.land_own(value, comparison, run));
            // An emit is an item, changed or not: a success, which ends `Pending` (spec §3.4).
            node.visible_state().succeed(phase::PENDING);
            landed
        },
    );
    let Some(landed) = landed else {
        // Refused, so nothing took them.
        crate::engine::lifetime::drops::drop_later(items, node.identity().runtime());
        return;
    };
    // Its streams are woken with no lock of the node held, as its outputs' are below (spec §11.4 step 1).
    if let Some((changed, release)) = landed_own {
        if changed {
            node.visible_state().notify_changes();
        }
        release(node.identity().runtime());
    }
    crate::engine::graph::outputs::release(node.outputs(), left, node.identity().runtime());
    landed.announce(node.as_node());
}

/// Writes the value a body returned, its run's last item: `emit { node: value }` as the body's last act, compared by
/// `equals`, without the box an emit written in the body makes (spec §3.6, §6.4).
pub(crate) fn returned<K: NodeValue, S: NodeShape>(
    node: &NodeRef,
    body: &crate::engine::graph::parts::BodyAndValue<K>,
    run: &RunControl,
    value: K,
    equals: Option<&Equals<K>>,
) {
    let cell: &ValueCell<K> = &body.value;
    let mut displaced: Displaced<K> = Displaced::default();
    let mut item: Option<K> = Some(value);
    let changed: Option<bool> = write_items(
        &**node,
        |land: &mut dyn FnMut()| {
            let _code: MutexGuard<'_, crate::engine::graph::node::BodyAndComparator<K>> = body.code.lock();
            land();
        },
        run,
        &mut item,
        |item: &Option<K>| -> Option<Comparison> {
            item.as_ref().map(|value: &K| compare(node.as_node(), cell, None, value, equals))
        },
        |item: &mut Option<K>, comparison: Option<Comparison>| -> bool {
            item.take().zip(comparison).is_some_and(|(value, comparison): (K, Comparison)| {
                land::<K, S>(node.as_node(), cell, value, comparison, CommitOrigin::Item(run), &mut displaced).is_some()
            })
        },
    );
    match changed {
        // Refused: dropped, as what a commit displaces is, once the write lock is released.
        None => displaced.discarded = item,
        // Its streams are woken with no lock of the node held (spec §11.4 step 1).
        Some(true) => node.visible_state().notify_changes(),
        Some(false) => {}
    }
    displaced.release(node.identity().runtime());
}
