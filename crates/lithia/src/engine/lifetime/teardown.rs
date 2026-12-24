// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Freeing a node, and detaching one that is freed or torn down: the steps both paths share (spec §10.1, §10.4).

use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::api::options::Equals;
use crate::engine::diag;
use crate::engine::graph::header::{Header, phase};
use crate::engine::graph::node::{BodySlot, Node, NodeRef, Parents};
use crate::engine::graph::parts::{AsyncBlock, BodyPart, ChromaPart, InputEdges, InputsPart, KeyedPart, OutputsPart};
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scheduling::{LetGo, SchedulingState};
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::{drops, support};

/// What a detached node still holds, released once nothing it held depends on the order.
#[must_use = "a detached node's generation and parents are released with `Detached::release`"]
pub(crate) struct Detached {
    parents: Option<Parents>,
}

/// Takes the node off its scope's live count and its parents' subscriber lists, and ends the lease
/// of the block that moved handles out, so they count before support is recomputed.
pub(crate) fn detach(header: &Header) -> Detached {
    #[cfg(feature = "test-util")]
    if header.lifetime.counted.swap(false, Ordering::SeqCst) {
        header.scope.node_freed();
    }
    let parents: Option<Parents> = header.inputs().and_then(|inputs: &InputEdges| inputs.parents.lock().take());
    if let Some(list) = parents.as_ref() {
        for parent in list {
            // The last reader leaving may leave a memo unread (spec §12).
            if parent.header().unsubscribe(header.id) {
                support::counts::check_unread(&**parent);
            }
        }
    }
    let lease: Option<SharedLease> = header.block().and_then(|block: &AsyncBlock| block.lease.lock().take());
    if let Some(lease) = lease {
        lease.end();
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

/// Freeing a node once its last reference drops: its open work closes, and what it holds is released, off the protocol
/// where a drop may run user code (spec §10.1, §10.3).
impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> Drop
    for Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    fn drop(&mut self) {
        let _op: Operation = op::enter();
        let header: &mut Header = &mut self.header;
        let ghost: bool = header.phase.load(Ordering::SeqCst) & phase::GHOST != 0;
        if header.diag.warn_first_run && !ghost && !header.diag.under_way.load(Ordering::Acquire) {
            diag::freed_before_first_run(header.site);
        }
        let detached: Detached = detach(header);
        let sched: &mut SchedulingState = header.parts.sched_mut();
        let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
        if let Some(runs) = sched.run_state_mut() {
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
            for served in std::mem::take(&mut runs.handover) {
                tokens.add(served.window, served.tokens);
            }
        }
        sched.subscribers.clear();
        sched.trace.clear();
        let mut generation: Vec<NodeRef> = Vec::new();
        let let_go: LetGo = sched.release_all(&mut generation);
        support::edges::creations_lost(&generation, let_go);
        let registered: bool = sched.registered;
        tokens.close();
        // Taken, not cloned: its count is one every thread on the runtime changes.
        let runtime: Option<Handle> = self.header.runtime.take();
        if let Some(value) = self.body.value().replace(None) {
            drops::drop_value(value, runtime.as_ref());
        }
        let (equals, code): (Option<Equals<Body::Value>>, BodySlot<Body::Value>) = self.body.take_all();
        // Key, kept inputs and a closure comparator may carry user drop glue, which teardown never runs inline.
        if let Some(equals) = equals {
            equals.release(runtime.as_ref());
        }
        if let Some(keyed) = self.header.parts.keyed.get_mut() {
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
        match code {
            Some(code) => drops::drop_later_taking(code, runtime),
            None => drop(runtime),
        }
        // A freed writer no longer supports its targets; its generation loses its creation edges.
        support::edges::writer_freed(&self.header, registered);
        detached.release(generation);
        crate::testing::progress::bump();
    }
}
