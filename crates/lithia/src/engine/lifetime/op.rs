// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The operation context and what waits on a thread until it holds no lock. Steps that drop references nest in one
//! operation per thread; the outermost settles their support and queues the payloads they free (spec §10.1).

use std::cell::RefCell;

use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::lifetime::drops::Parcels;

/// What waits on this thread until it holds no lock, and what holds each part back.
pub(super) struct ThreadQueue {
    /// Open operations; their settling waits for the outermost.
    operations: u32,
    /// Open drop gathers, every operation's among them; payloads wait for the outermost.
    pub(super) gathers: u32,
    /// Whether references are being dropped, nodes settled and resumed.
    settling: bool,
    /// Whether gathered payloads are being dropped: what that gathers joins the run.
    pub(super) dropping: bool,
    /// Whether parents are being released: the nodes that frees only add theirs.
    pub(super) releasing: bool,
    /// Nodes whose support counts changed.
    settles: Vec<NodeRef>,
    /// References a walk took, dropped once the caller's locks are released.
    drop_after_unlock: Vec<NodeRef>,
    /// Nodes no creator holds any more, started again once released references are dropped.
    resumes: Vec<WeakNodeRef>,
    /// Payloads to drop, one parcel per runtime.
    pub(super) parcels: Parcels,
    /// Parents of freed nodes, released one at a time.
    pub(super) parents: Vec<NodeRef>,
}

crate::engine::sync::thread_local! {
    static THREAD_QUEUE: RefCell<ThreadQueue> = const {
        RefCell::new(ThreadQueue {
            operations: 0,
            gathers: 0,
            settling: false,
            dropping: false,
            releasing: false,
            settles: Vec::new(),
            drop_after_unlock: Vec::new(),
            resumes: Vec::new(),
            parcels: Parcels::new_const(),
            parents: Vec::new(),
        })
    };
}

/// Applies `change` to this thread's queue, which must run no user code; `None` while the thread shuts down.
pub(super) fn with_queue<R>(change: impl FnOnce(&mut ThreadQueue) -> R) -> Option<R> {
    THREAD_QUEUE.try_with(|queue: &RefCell<ThreadQueue>| change(&mut queue.borrow_mut())).ok()
}

/// Runs `step` on what `next` gives until it gives nothing, unless the loop that `running` marks is under way.
pub(super) fn drain<S>(
    running: fn(&mut ThreadQueue) -> &mut bool,
    next: fn(&mut ThreadQueue) -> Option<S>,
    mut step: impl FnMut(S),
) {
    if with_queue(|queue: &mut ThreadQueue| std::mem::replace(running(queue), true)) != Some(false) {
        return;
    }
    struct Reset(fn(&mut ThreadQueue) -> &mut bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            with_queue(|queue: &mut ThreadQueue| *(self.0)(queue) = false);
        }
    }
    let _reset: Reset = Reset(running);
    while let Some(taken) = with_queue(next).flatten() {
        step(taken);
    }
}

/// An operation that drops references; its support settles when the outermost one ends, and the
/// payloads that frees drop together once it has.
pub(crate) struct Operation {
    _drops: crate::engine::lifetime::drops::DropGatherGuard,
}

/// Enters an operation on this thread.
pub(crate) fn enter() -> Operation {
    #[cfg(lithia_loom)]
    crate::engine::exec::model::busy();
    let drops: crate::engine::lifetime::drops::DropGatherGuard = crate::engine::lifetime::drops::gather_drops();
    with_queue(|queue: &mut ThreadQueue| queue.operations += 1);
    Operation { _drops: drops }
}

impl Drop for Operation {
    fn drop(&mut self) {
        let outermost: Option<bool> = with_queue(|queue: &mut ThreadQueue| {
            queue.operations -= 1;
            queue.operations == 0
        });
        if outermost == Some(true) {
            run();
        }
        #[cfg(lithia_loom)]
        crate::engine::exec::model::idle();
    }
}

/// Queues `node` to be settled, at once outside an operation. Returns it if this thread is shutting
/// down, for the caller to settle inline.
pub(crate) fn settle_later(node: NodeRef) -> Option<NodeRef> {
    let mut node: Option<NodeRef> = Some(node);
    let outside: Option<bool> = with_queue(|queue: &mut ThreadQueue| {
        queue.settles.extend(node.take());
        queue.operations == 0
    });
    if outside == Some(true) {
        run();
    }
    node
}

/// Holds `keep` until the operation under way ends, so it is never dropped under a caller's lock;
/// returns it when no operation is under way.
pub(crate) fn keep_to_end(keep: Vec<NodeRef>) -> Option<Vec<NodeRef>> {
    let mut keep: Option<Vec<NodeRef>> = Some(keep);
    with_queue(|queue: &mut ThreadQueue| {
        if (queue.operations > 0 || queue.settling)
            && let Some(keep) = keep.take()
        {
            queue.drop_after_unlock.extend(keep);
        }
    });
    keep
}

/// What settling does next, in order: references go first, then settling, and resumptions after both, so that a
/// node freed meanwhile gets no task.
enum NextLoopStep {
    Drop(Vec<NodeRef>),
    Settle(Vec<NodeRef>),
    Resume(Vec<WeakNodeRef>),
}

impl ThreadQueue {
    fn next_step(&mut self) -> Option<NextLoopStep> {
        if !self.drop_after_unlock.is_empty() {
            Some(NextLoopStep::Drop(std::mem::take(&mut self.drop_after_unlock)))
        } else if !self.settles.is_empty() {
            Some(NextLoopStep::Settle(std::mem::take(&mut self.settles)))
        } else {
            (!self.resumes.is_empty()).then(|| NextLoopStep::Resume(std::mem::take(&mut self.resumes)))
        }
    }
}

impl NextLoopStep {
    fn run(self) {
        match self {
            NextLoopStep::Drop(keep) => drop(keep),
            NextLoopStep::Settle(settles) => {
                let mut reached: Vec<NodeRef> = Vec::new();
                for node in settles {
                    crate::engine::lifetime::support::counts::settle_one(&node, &mut reached);
                }
                with_queue(|queue: &mut ThreadQueue| queue.settles.append(&mut reached));
            }
            NextLoopStep::Resume(resumes) => {
                for node in resumes.iter().filter_map(std::sync::Weak::upgrade) {
                    crate::engine::protocol::after_unlock::resume(&node);
                }
            }
        }
    }
}

/// Settles and resumes until nothing is left; references are dropped outside any lock.
fn run() {
    drain(|queue: &mut ThreadQueue| &mut queue.settling, ThreadQueue::next_step, NextLoopStep::run);
}

/// Starts `node` again once the current operation has dropped what it released: no creator gates
/// it now (spec §7.2, Creator order).
pub(crate) fn defer_resume(node: &NodeRef) {
    let weak: WeakNodeRef = std::sync::Arc::downgrade(node);
    let outside: Option<bool> = with_queue(|queue: &mut ThreadQueue| {
        queue.resumes.push(weak);
        queue.operations == 0
    });
    match outside {
        Some(true) => run(),
        Some(false) => {}
        // The thread is shutting down, and the caller has settled the node.
        None => crate::engine::protocol::after_unlock::resume(node),
    }
}
