// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Freeing a node, and detaching one that is freed or torn down: the steps both paths share (spec §10.1, §10.4).

use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::api::options::Equals;
use crate::engine::diag;
use crate::engine::graph::node::{AnyNode, Node, NodeRef, Parents};
use crate::engine::graph::parts::{BodyPart, ChromaPart, InputEdges, InputsPart, KeyedPart, OutputsPart, ReplacedCode};
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scheduling::run_slot::{FirstPollsDue, ServedList};
use crate::engine::graph::scheduling::{LetGo, SchedulingState};
use crate::engine::lifetime::drops;
use crate::engine::lifetime::last_item::LostParents;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support;

/// What a detached node still holds, released once nothing it held depends on the order.
#[must_use = "a detached node's generation and parents are released with `Detached::release`"]
pub(crate) struct Detached {
    parents: Option<Parents>,
}

/// Takes the node off its scope's live count and its parents' subscriber lists.
pub(crate) fn detach(node: &dyn AnyNode) -> Detached {
    #[cfg(feature = "test-util")]
    if node.lifetime().counted.swap(false, Ordering::SeqCst) {
        node.identity().scope.node_freed();
    }
    let parents: Option<Parents> = node.inputs().and_then(|inputs: &InputEdges| inputs.parents.lock().take());
    if let Some(list) = parents.as_ref() {
        for parent in list {
            // The last reader leaving may leave a memo unread (spec §12).
            if parent.scheduling().unsubscribe(node.identity().id) {
                support::counts::check_unread(&**parent);
            }
        }
    }
    Detached { parents }
}

impl Detached {
    /// Releases the node's generation, then its parents, iteratively so long chains cannot overflow.
    pub(crate) fn release(self, generation: Vec<NodeRef>) {
        crate::engine::lifetime::support::edges::release_generation(generation);
        if let Some(list) = self.parents {
            crate::engine::lifetime::drops::release_parents(list);
        }
    }
}

/// What a freed node's scheduling state still held, released once nothing it held depends on the order.
struct EndedScheduling {
    generation: Vec<NodeRef>,
    /// The last items a failure held it back from.
    lost_parents: Option<Box<LostParents>>,
    /// Whether its writer edges counted on its targets.
    registered: bool,
}

/// Closes the open work of a freed node, whose scheduling state `sched` nothing else reaches.
fn end_scheduling(sched: &mut SchedulingState) -> EndedScheduling {
    let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
    let mut lost_parents: Option<Box<LostParents>> = None;
    if let Some(runs) = sched.run_state_mut() {
        lost_parents = runs.lost_parents.take();
        for (_, entry) in std::mem::take(&mut runs.entries) {
            tokens.push(entry.window);
        }
        if let Some(slot) = runs.run_in_flight.take() {
            // Woken, a parked run finds its node gone and drops its future, captures included.
            slot.control.cancel();
            slot.control.wake();
            for served in slot.served {
                tokens.add(served.window, served.tokens);
            }
        }
        let waiting: ServedList =
            runs.first_polls_due.take().map(|due: Box<FirstPollsDue>| due.served).unwrap_or_default();
        for served in std::mem::take(&mut runs.handover).into_iter().chain(waiting) {
            tokens.add(served.window, served.tokens);
        }
    }
    sched.subscribers.clear();
    sched.trace.clear();
    let mut generation: Vec<NodeRef> = Vec::new();
    let let_go: LetGo = sched.release_all(&mut generation);
    support::edges::creations_lost(&generation, let_go);
    tokens.close();
    EndedScheduling { generation, lost_parents, registered: sched.registered }
}

/// Freeing a node once its last reference drops: its open work closes, and what it holds is released, off the protocol
/// where a drop may run user code (spec §10.1, §10.3).
impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> Drop
    for Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    fn drop(&mut self) {
        let _op: Operation = op::enter();
        let ghost: bool = self.visible_state.is_ghost();
        if self.diagnostics.warn_first_run && !ghost && !self.diagnostics.under_way.load(Ordering::Acquire) {
            diag::freed_before_first_run(self.identity.site);
        }
        // Woken, a load finds its node gone and drops its future.
        let erased: &dyn AnyNode = self;
        erased.drop_every_load().wake();
        let detached: Detached = detach(self);
        let EndedScheduling { generation, lost_parents, registered }: EndedScheduling =
            end_scheduling(self.scheduling.state.get_mut());
        // Taken, not cloned: its count is one every thread on the runtime changes.
        let runtime: Option<Handle> = self.identity.runtime.take();
        self.release_parts(runtime);
        // A freed writer no longer supports its targets; its generation loses its creation edges.
        support::edges::writer_freed(self, registered);
        detached.release(generation);
        drop(lost_parents);
        crate::testing::progress::bump();
    }
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
    Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    /// Releases what a freed node's parts hold that may carry user drop glue, the body last, which takes `runtime`
    /// (spec §10.3).
    fn release_parts(&mut self, runtime: Option<Handle>) {
        if let Some(value) = self.body.value().replace(None) {
            drops::drop_value(value, runtime.as_ref());
        }
        if let Some(outputs) = self.outputs.get() {
            for output in &outputs.cells {
                output.end_streams();
                output.release_value(runtime.as_ref());
                output.release_comparator(runtime.as_ref());
            }
        }
        let (equals, code): (Option<Equals<Body::Value>>, Body::Code) = self.body.take_all();
        // Key, kept inputs and a closure comparator may carry user drop glue, which teardown never runs inline.
        if let Some(equals) = equals {
            equals.release(runtime.as_ref());
        }
        if let Some(keyed) = self.keyed.get_mut() {
            if let Some(key) = keyed.key.take() {
                drops::drop_later(key, runtime.as_ref());
            }
            if let Some(captured) = keyed.captured.get_mut().take() {
                captured.release(runtime.as_ref());
            }
        }
        // The body last, which most nodes that need their runtime defer: it hands the handle on to its parcel. A
        // run holds a clone of it only during a poll, which holds the node too, so here it is the body's last
        // reference.
        // A block's lease ends as it stops, so what it moved out counts before support is recomputed.
        match code.stop() {
            Some(code) => drops::drop_later_taking(code, runtime),
            None => drop(runtime),
        }
    }
}
