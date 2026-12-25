// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Freeing a node, and detaching one that is freed or torn down: the steps both paths share (spec §10.1, §10.4).

use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::engine::diag;
use crate::engine::graph::header::{HeaderRecord, phase};
use crate::engine::graph::node::{NodeRef, Parents};
use crate::engine::graph::parts::{AsyncBlock, HeaderTail, InputEdges};
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scheduling::{LetGo, SchedulingState};
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support;

/// What a detached node still holds, released once nothing it held depends on the order.
#[must_use = "a detached node's generation and parents are released with `Detached::release`"]
pub(crate) struct Detached {
    parents: Option<Parents>,
}

/// Takes the node off its scope's live count and its parents' subscriber lists, and ends the lease
/// of the block that moved handles out, so they count before support is recomputed.
pub(crate) fn detach<T: ?Sized + HeaderTail>(header: &HeaderRecord<T>) -> Detached {
    #[cfg(feature = "test-util")]
    if header.lifetime.counted.swap(false, Ordering::SeqCst) {
        header.scope.node_freed();
    }
    let parents: Option<Parents> = header.parts.inputs().and_then(|inputs: &InputEdges| inputs.parents.lock().take());
    if let Some(list) = parents.as_ref() {
        for parent in list {
            // The last reader leaving may leave a memo unread (spec §12).
            if parent.header().unsubscribe(header.id) {
                support::counts::check_unread(&**parent);
            }
        }
    }
    let lease: Option<SharedLease> = header.parts.block().and_then(|block: &AsyncBlock| block.lease.lock().take());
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
impl<T: ?Sized + HeaderTail> Drop for HeaderRecord<T> {
    fn drop(&mut self) {
        let _op: Operation = op::enter();
        let ghost: bool = self.phase.load(Ordering::SeqCst) & phase::GHOST != 0;
        if self.diag.warn_first_run && !ghost && !self.diag.under_way.load(Ordering::Acquire) {
            diag::freed_before_first_run(self.site);
        }
        let detached: Detached = detach(self);
        let sched: &mut SchedulingState = self.scheduling.get_mut();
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
        let runtime: Option<Handle> = self.runtime.take();
        self.parts.free(runtime);
        // A freed writer no longer supports its targets; its generation loses its creation edges.
        support::edges::writer_freed(self, registered);
        detached.release(generation);
        crate::testing::progress::bump();
    }
}
