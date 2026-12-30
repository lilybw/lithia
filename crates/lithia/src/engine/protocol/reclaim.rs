// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Reclaiming a keyed node: the lookup in its creator's holdover, the refresh that hands it a new creation's value,
//! body and captures, and giving it back when it cannot be reused (spec §10.1, Keyed nodes).

use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use smallvec::SmallVec;
use tokio::runtime::Handle;

use crate::NodeValue;
use crate::api::options::{Equals, Policies};
use crate::engine::context;
use crate::engine::graph::async_block::{AsyncBlock, CurrentBlock};
use crate::engine::graph::ids::{NodeId, RunId};
use crate::engine::graph::keyed::{
    CapturedComparisonInputs, KeyDetector, LastGiven, LastGivenValues, LoadGiven, has_key,
};
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, NodeRef, Parents, TypedNodeRef};
use crate::engine::graph::outputs::{AnyOutput, OutputShape};
use crate::engine::graph::parts::{BodyPart, Edge, KeyAndCapturedInputs, ReplacedCode};
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::scheduling::{CreatorState, SchedulingLockGuard, SchedulingState};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::{drops, last_item, support};
use crate::engine::protocol::first_poll::HeldWindows;
use crate::engine::protocol::{after_unlock, batch, lifecycle};
use crate::engine::run::control::RunControl;
use crate::engine::run::load::UnstartedLoad;
use crate::engine::sync::MutexGuard;

/// The creator of keyed creations made here: the node whose run is being polled, unless disposed.
pub(crate) fn creator() -> Option<NodeRef> {
    let run: Arc<RunControl> = context::creating_run()?;
    run.node.upgrade()
}

/// Whether `creator`, whose scheduling state `sched` is locked, holds what is created here: it is not disposed and, in a
/// load's code, no run of it has started since the one that handed the load over (spec §10.1, Generations).
pub(crate) fn holds_creations(creator: &dyn AnyNode, sched: &SchedulingState) -> bool {
    let is_last = |run: RunId| -> bool { creator.scheduling().current_run.load(Ordering::SeqCst) == run };
    !sched.disposed && context::run_of_a_load().is_none_or(is_last)
}

/// Reclaims the creator's held-over node with this key, site, value type, policies, outputs and edges into the current
/// generation's keyed set; the site decides its parts (spec §10.1, Keyed nodes).
pub(crate) fn reclaim(
    key: KeyDetector<'_>,
    value_type: TypeId,
    shape: &Policies,
    outputs: &[OutputShape],
    edges: &[Edge],
) -> Option<NodeRef> {
    let KeyDetector { site, hash, value } = key;
    let creator: NodeRef = creator()?;
    let fits = |candidate: &dyn AnyNode| -> bool {
        std::ptr::eq(candidate.identity().site, site)
            && candidate.keyed().is_some_and(|keyed: &KeyAndCapturedInputs| keyed.value_type == value_type)
            && candidate.identity().shape == *shape
            && !candidate.every_visible_state().any(VisibleState::is_ghost)
            && candidate
                .outputs()
                .iter()
                .map(|cell: &Arc<dyn AnyOutput>| cell.shape())
                .eq(outputs.iter().copied())
            // Its parents' subscriber entries hold what it reads of each, so a refresh cannot change it.
            && *candidate.edges() == *edges
    };
    loop {
        let (candidates, created): (Vec<NodeRef>, Vec<NodeRef>) = {
            let guard: SchedulingLockGuard<'_> = creator.scheduling().lock();
            if !holds_creations(creator.as_node(), &guard) {
                return None;
            }
            match guard.creations.as_deref() {
                Some(creations) => {
                    (creations.holdover.bucket(hash, fits), creations.keyed_nodes.bucket(hash, |_: &dyn AnyNode| true))
                }
                None => (Vec::new(), Vec::new()),
            }
        };
        // Keys are compared with the scheduling lock released, as they run user code.
        let duplicate: bool = created.iter().any(|node: &NodeRef| has_key(node, hash, value));
        let chosen: Option<NodeRef> = candidates.into_iter().find(|node: &NodeRef| has_key(node, hash, value));
        let found: Option<NodeRef> = match chosen {
            None => None,
            Some(node) => {
                let mut guard: SchedulingLockGuard<'_> = creator.scheduling().lock();
                if !holds_creations(creator.as_node(), &guard) {
                    return None;
                }
                // A candidate gone meanwhile is looked for again.
                let creations: &mut CreatorState = guard.creations_mut();
                let Some(taken) = creations.holdover.take(hash, node.identity().id) else {
                    continue;
                };
                creations.keyed_nodes.insert(taken.clone());
                Some(taken)
            }
        };
        // A fresh node's creation reports it as the node joins its creator.
        if duplicate && found.is_some() {
            crate::engine::diag::duplicate_key(site);
        }
        return found;
    }
}

/// Gives a reclaimed node back: its creator's generation lets go of it at once.
pub(crate) fn unclaim(node: &NodeRef) {
    let creator: Option<NodeRef> = creator();
    let released: Option<NodeRef> = creator.as_ref().and_then(|creator: &NodeRef| {
        let mut guard: SchedulingLockGuard<'_> = creator.scheduling().lock();
        guard.lose_edges();
        let removed: Option<NodeRef> = guard
            .creations
            .as_deref_mut()
            .and_then(|creations: &mut CreatorState| creations.keyed_nodes.remove(node.identity().id));
        if let Some(removed) = removed.as_ref() {
            support::edges::creation_lost(removed.lifetime());
        }
        removed
    });
    if let Some(released) = released {
        support::edges::release_generation(vec![released]);
    }
}

/// Its creator's run has reclaimed `node`, refreshed if need be: it may run again (spec §7.2).
pub(crate) fn mark_decided<K: NodeValue>(node: &TypedNodeRef<K>) {
    node.as_node().lifetime().set_undecided(false);
    let erased: NodeRef = node.clone();
    after_unlock::resume(&erased);
}

/// Hands a reclaimed node what the new creation brought: its comparators, a source node its value, a body its code and
/// captures, then a rerun (spec §10.1, Keyed nodes). Counts the returned handle as an anchor.
pub(crate) fn refresh<Body: BodyPart>(
    node: &TypedNodeRef<Body::Value>,
    value: Body::Value,
    code: Body::Code,
    inputs: CapturedComparisonInputs,
    equals: Option<Equals<Body::Value>>,
    outputs: &[Arc<dyn AnyOutput>],
) {
    support::rise::add_anchors(node.as_node().lifetime(), 1, || -> NodeRef { node.clone() });
    adopt_comparator(node, equals);
    hand_over_outputs(node, outputs);
    if !Body::HAS_BODY {
        ValueLocation::Node(node.clone()).give(value);
        keep_inputs(node, inputs);
        return;
    }
    replace_body::<Body>(node, inputs, |body: &Body, dropped: &mut DroppedLoads| -> Body::Code {
        body.replace_code(node.as_node(), code, dropped)
    });
    // The unused initial value; one whose drop can run user code drops once this thread holds no lithia lock.
    drops::drop_owned(value, node.as_node().identity().runtime());
}

/// Hands a reclaimed source node what the new creation's block left as it ran, each compared for itself: a value with the
/// one given last, a load by what each is made of (spec §4.7, §10.1, Keyed nodes).
pub(crate) fn refresh_by_block<K: NodeValue>(
    node: &TypedNodeRef<K>,
    emitted: Option<K>,
    loads: Vec<UnstartedLoad>,
    inputs: CapturedComparisonInputs,
    equals: Option<Equals<K>>,
    outputs: &[Arc<dyn AnyOutput>],
) {
    let runtime: Option<&Handle> = node.as_node().identity().runtime();
    let gives_its_own: bool = emitted.is_some() || loads.iter().any(|load: &UnstartedLoad| load.load.output.is_none());
    // Compared first, as that runs user code: whatever comes from outside meanwhile is the later write.
    let (given_already, mut starting): (Vec<UnstartedLoad>, Vec<UnstartedLoad>) =
        loads.into_iter().partition(|load: &UnstartedLoad| was_given(node.as_node(), load));
    let given_again: Vec<Option<u32>> = given_already.iter().map(|load: &UnstartedLoad| load.load.output).collect();
    // What the next run gives these it gives them anew: each run is compared with the one before it.
    let given_a_load = |output: Option<u32>| -> bool {
        given_already.iter().chain(&starting).any(|load: &UnstartedLoad| load.load.output == output)
    };
    let outputs_given_nothing = (0..)
        .zip(outputs)
        .filter(|(_, cell): &(u32, &Arc<dyn AnyOutput>)| matches!(cell.first_given(), LastGiven::Nothing))
        .map(|(index, _): (u32, &Arc<dyn AnyOutput>)| Some(index))
        .filter(|output: &Option<u32>| !given_a_load(*output));
    let given_nothing = (!gives_its_own).then_some(None).into_iter().chain(outputs_given_nothing);
    note_given(node.as_node(), given_nothing.map(|output: Option<u32>| (output, LastGiven::Nothing)));
    // Before anything is given, or what the code of the block before emits yet could land over that; a block that hands no
    // loads over leaves a node none.
    let block: Option<&AsyncBlock<K>> = node.as_node().body_as_any().downcast_ref::<AsyncBlock<K>>();
    let came = |block: &AsyncBlock<K>| block.a_newer_block_came(node.as_node(), &given_again, gives_its_own);
    let ended: DroppedLoads = block.map(came).unwrap_or_default();
    let own_load_ended: bool = !ended.is_empty();
    let_go_of(ended);
    adopt_comparator(node, equals);
    // What the block emitted before a load given already stood in for what that load gives.
    let mut own: Option<K> = emitted;
    for load in &given_already {
        match load.load.output {
            Some(index) => outputs[index as usize].release_value(runtime),
            None => own.take().into_iter().for_each(|stood_in: K| drops::drop_owned(stood_in, runtime)),
        }
    }
    if let Some(value) = own {
        ValueLocation::Node(node.clone()).give(value);
    }
    hand_over_outputs(node, outputs);
    drops::drop_later(given_already, runtime);
    // A load that ended leaves its wait for the block's run to end.
    if starting.is_empty() && !own_load_ended {
        keep_inputs(node, inputs);
        return;
    }
    let given: Vec<LoadGiven> = UnstartedLoad::take_what_each_is_made_of(&mut starting);
    replace_body(node, inputs, |body: &AsyncBlock<K>, dropped: &mut DroppedLoads| -> CurrentBlock<K> {
        body.replace_beside(node.as_node(), CurrentBlock::that_hands_over(starting), dropped)
    });
    let given = given.into_iter().map(|(output, made_of): LoadGiven| (output, LastGiven::Load(made_of)));
    note_given(node.as_node(), given);
}

/// Whether the maker of `node` gave a load made of the same last where `load` goes; compared with no lock held.
fn was_given(node: &dyn AnyNode, load: &UnstartedLoad) -> bool {
    let last: Option<CapturedComparisonInputs> =
        node.keyed().and_then(|keyed: &KeyAndCapturedInputs| keyed.last_given.lock().load(load.load.output));
    let (Some(last), Some(made_of)) = (last, &load.made_of) else { return false };
    let same: bool = last.same(made_of);
    last.release(node.identity().runtime());
    same
}

/// Leaves a reclaimed node as it is, whose creation captured what the one before it did, but for its comparator.
pub(crate) fn refresh_unchanged<K: NodeValue>(
    node: &TypedNodeRef<K>,
    inputs: CapturedComparisonInputs,
    equals: Option<Equals<K>>,
) {
    adopt_comparator(node, equals);
    keep_inputs(node, inputs);
}

/// Notes what the maker of `node` gave its outputs and its own value.
fn note_given(node: &dyn AnyNode, given: impl IntoIterator<Item = (Option<u32>, LastGiven)>) {
    let Some(keyed) = node.keyed() else { return };
    let replaced: Vec<LastGiven> = {
        let mut last_given: MutexGuard<'_, LastGivenValues> = keyed.last_given.lock();
        given.into_iter().map(|(output, given): (Option<u32>, LastGiven)| last_given.note(output, given)).collect()
    };
    drops::drop_later(replaced, node.identity().runtime());
}

/// Gives `node` a reclaiming creation's comparator, if there is one.
fn adopt_comparator<K: NodeValue>(node: &TypedNodeRef<K>, equals: Option<Equals<K>>) {
    if let Some(old) = node.adopt_equals(equals) {
        old.release(node.as_node().identity().runtime());
    }
}

/// Hands the outputs of `node` what the new creation declared `outputs` with, and what its block emitted to them.
fn hand_over_outputs<K: NodeValue>(node: &TypedNodeRef<K>, outputs: &[Arc<dyn AnyOutput>]) {
    let node: NodeRef = node.clone();
    outputs.iter().for_each(|cell: &Arc<dyn AnyOutput>| cell.hand_over_to(&node));
}

/// Keeps `inputs`, which the next creation with the key is compared with.
fn keep_inputs<K: NodeValue>(node: &TypedNodeRef<K>, inputs: CapturedComparisonInputs) {
    let old: Option<CapturedComparisonInputs> = match node.keyed() {
        Some(keyed) => keyed.captured.lock().replace(inputs),
        None => Some(inputs),
    };
    if let Some(old) = old {
        old.release(node.as_node().identity().runtime());
    }
}

/// Has `replace` put code that captured `inputs` in the place of `node`'s body, for a run of its own.
fn replace_body<Body: BodyPart>(
    node: &TypedNodeRef<Body::Value>,
    inputs: CapturedComparisonInputs,
    replace: impl FnOnce(&Body, &mut DroppedLoads) -> Body::Code,
) {
    // Its creator is one that can run, which keeps a keyed node of its own from becoming one (`may_be_refreshed`).
    debug_assert!(!node.as_node().is_constant(), "lithia: a constant refreshed");
    replace_code(node, replace);
    let disposed: SmallVec<[NodeId; 1]> = disposed_parents(node.as_node());
    last_item::take_along(&mut node.as_node().scheduling().lock(), &disposed);
    let erased: NodeRef = node.clone();
    // A run that is due already, gated until now, runs the new body: no rerun is needed for it.
    let has_a_run_to_start: bool = node.as_node().is_derived()
        && node
            .as_node()
            .scheduling()
            .lock()
            .run_state()
            .is_some_and(crate::engine::graph::scheduling::RunSchedule::has_a_run_to_start);
    if !has_a_run_to_start {
        batch::record_refresh(&erased);
    }
    keep_inputs(node, inputs);
}

/// The nodes and outputs `node` reads that were disposed of.
fn disposed_parents(node: &dyn AnyNode) -> SmallVec<[NodeId; 1]> {
    let list: Option<Parents> = node.lock_parents().and_then(|list: MutexGuard<'_, Option<Parents>>| list.clone());
    let disposed_of = |parent: &NodeRef| -> SmallVec<[NodeId; 1]> {
        let is_disposed =
            |edge: &&Edge| edge.parent == parent.identity().id && parent.sub_node_is_disposed(edge.sub_node);
        let id = |edge: &Edge| parent.id_of(edge.sub_node.output());
        node.edges().iter().filter(is_disposed).map(id).collect()
    };
    list.iter().flatten().flat_map(disposed_of).collect()
}

/// Ends the loads that a refresh `dropped`, with no lock held: what comes in their place runs once the creator's poll is
/// delivered, in that poll's windows alone, as after a stopped run.
fn let_go_of(mut dropped: DroppedLoads) {
    let held: HeldWindows = dropped.take_windows();
    dropped.wake();
    held.let_go().close();
}

/// Has `replace` put other code in the place of `node`'s body, and return what it replaced: a block's run ends with it.
fn replace_code<Body: BodyPart>(
    node: &TypedNodeRef<Body::Value>,
    replace: impl FnOnce(&Body, &mut DroppedLoads) -> Body::Code,
) {
    let Some(body) = node.as_node().body_as_any().downcast_ref::<Body>() else {
        unreachable!("lithia: a node reclaimed at a site that makes another kind");
    };
    let mut dropped: DroppedLoads = DroppedLoads::default();
    let old: Body::Code = replace(body, &mut dropped);
    let erased: NodeRef = node.clone();
    if node.is_async_source() {
        lifecycle::kill_overtaken_run(&erased);
    }
    let_go_of(dropped);
    if let Some(old) = old.stop() {
        drops::drop_later(old, node.as_node().identity().runtime());
    }
}

/// A reclaimed node keeps its lineage, which the creator's next run then finds too.
pub(crate) fn keep_lineage(node: &dyn AnyNode) {
    let creator: Option<NodeRef> = creator();
    if let (Some(creator), Some(lineage), Some(key)) = (creator, node.lifetime().lineage(), node.key()) {
        creator.lineage_root().keep_keyed(std::ptr::from_ref(node.identity().site).addr(), key.hash, lineage);
    }
}
