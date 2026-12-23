// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Freeing a node, and detaching one that is freed or torn down: the steps both paths share (spec §10.1, §10.4).

use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::api::options::Equals;
use crate::engine::diag;
use crate::engine::graph::epoch::Tokens;
use crate::engine::graph::header::{Header, phase};
use crate::engine::graph::node::{BodySlot, NodeRef, Parents};
use crate::engine::graph::parts::{AsyncBlock, ParentEdges, RuntimeHandle};
use crate::engine::graph::sched::{LetGo, Sched};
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
    let parents: Option<Parents> = header.parent_edges().and_then(|edges: &ParentEdges| edges.parents.lock().take());
    if let Some(list) = parents.as_ref() {
        for parent in list {
            // The last reader leaving may leave a memo unread (spec §12).
            if parent.header().unsubscribe(header.id) {
                support::counts::check_unread(parent.header());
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

crate::engine::graph::parts::impl_for_every_record!(
    /// Freeing a node once its last reference drops: its open work closes, and what it holds is released, off the
    /// protocol where a drop may run user code (spec §10.1, §10.3).
    impl Drop {
        fn drop(&mut self) {
            let _op: Operation = op::enter();
            let header: &mut Header = &mut self.header;
            let ghost: bool = header.phase.load(Ordering::SeqCst) & phase::GHOST != 0;
            if header.diag.warn_first_run && !ghost && !header.diag.under_way.load(Ordering::Acquire) {
                diag::freed_before_first_run(header.site);
            }
            let detached: Detached = detach(header);
            let sched: &mut Sched = header.parts.sched_mut();
            let mut tokens: Tokens = Tokens::new();
            if let Some(runs) = sched.run_state_mut() {
                for (_, entry) in std::mem::take(&mut runs.entries) {
                    tokens.push(entry.epoch);
                }
                if let Some(slot) = runs.run.take() {
                    // Woken, a parked run finds its node gone and drops its future, captures included.
                    slot.shared.cancel();
                    slot.shared.wake();
                    for served in slot.served {
                        tokens.add(served.epoch, served.tokens);
                    }
                }
                for served in std::mem::take(&mut runs.handover) {
                    tokens.add(served.epoch, served.tokens);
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
            let runtime: Option<Handle> =
                self.header.parts.runtime.get_mut().and_then(|runtime: &mut RuntimeHandle| runtime.0.take());
            if let Some(value) = self.typed.value.replace(None) {
                drops::drop_value(value, runtime.as_ref());
            }
            let (equals, body): (Option<Equals<K>>, BodySlot<K>) = self.typed.code.take_all();
            // Key, kept inputs and a closure comparator may carry user drop glue, which teardown never runs inline.
            if let Some(equals) = equals {
                equals.release(runtime.as_ref());
            }
            if let Some(keyed) = self.header.parts.keyed.get_mut() {
                if let Some(key) = keyed.key.take() {
                    drops::drop_later(key, runtime.as_ref());
                }
                if let Some(inputs) = keyed.inputs.get_mut().take() {
                    inputs.release(runtime.as_ref());
                }
            }
            // The body last, which most nodes that need their runtime defer: it hands the handle on to its parcel. A
            // run holds a clone of it only during a poll, which holds the node too, so here it is the body's last
            // reference.
            match body {
                Some(body) => drops::drop_later_taking(body, runtime),
                None => drop(runtime),
            }
            // A freed writer no longer supports its targets; its generation loses its creation edges.
            support::edges::writer_freed(&self.header, registered);
            detached.release(generation);
            crate::testing::progress::bump();
        }
    }
);
