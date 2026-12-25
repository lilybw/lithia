// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The operation context: steps that drop references nest in one operation per thread; the outermost
//! settles their support, runs their trials and queues the payloads they free, together (spec §10.1).

use std::cell::RefCell;

use crate::engine::graph::node::{NodeRef, WeakNodeRef};

/// Nodes to settle and trials to run on this thread, and references to drop, handled when the outermost operation ends.
struct OperationState {
    depth: u32,
    running: bool,
    /// Nodes whose support counts changed, each with whether one fell.
    settles: Vec<(NodeRef, bool)>,
    /// Supported nodes on possible loops that a fall left counted only from inside loops.
    candidates: Vec<NodeRef>,
    /// References a walk took, dropped once the caller's locks are released.
    drop_after_unlock: Vec<NodeRef>,
    /// Nodes no creator holds any more, started again once released references are dropped.
    resumes: Vec<WeakNodeRef>,
    /// Nodes this thread's crossings marked with a cascade in flight, lifted once its cascades are done.
    marked: Vec<WeakNodeRef>,
    /// Falls, candidates and rises, and the nodes the rises walked, since they were last reported.
    falls: u64,
    noted: u64,
    rises: u64,
    rise_walked: u64,
    rise_most: u64,
}

crate::engine::sync::thread_local! {
    static OP: RefCell<OperationState> = const {
        RefCell::new(OperationState {
            depth: 0,
            running: false,
            settles: Vec::new(),
            candidates: Vec::new(),
            drop_after_unlock: Vec::new(),
            resumes: Vec::new(),
            marked: Vec::new(),
            falls: 0,
            noted: 0,
            rises: 0,
            rise_walked: 0,
            rise_most: 0,
        })
    };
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
    let _ = OP.try_with(|op: &RefCell<OperationState>| op.borrow_mut().depth += 1);
    Operation { _drops: drops }
}

impl Drop for Operation {
    fn drop(&mut self) {
        let outermost: bool = OP
            .try_with(|op: &RefCell<OperationState>| {
                let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
                op.depth -= 1;
                op.depth == 0 && !op.running
            })
            .unwrap_or(false);
        if outermost {
            run();
        }
        #[cfg(lithia_loom)]
        crate::engine::exec::model::idle();
    }
}

/// Queues `node` to be settled, at once outside an operation. Returns it if this thread is shutting
/// down, for the caller to settle inline.
pub(crate) fn settle_later(node: NodeRef, fell: bool) -> Option<(NodeRef, bool)> {
    let mut node: Option<(NodeRef, bool)> = Some((node, fell));
    let now: Option<bool> = OP
        .try_with(|op: &RefCell<OperationState>| {
            let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
            if let Some(entry) = node.take() {
                op.settles.push(entry);
            }
            op.depth == 0 && !op.running
        })
        .ok();
    if now == Some(true) {
        run();
    }
    node
}

/// Records a node this thread's crossing marked with a cascade in flight, for its operation to lift once
/// its cascades are done; a thread shutting down leaves it to the walks that pass it (spec §10.1).
pub(crate) fn note_marked(node: WeakNodeRef) {
    let _ = OP.try_with(|op: &RefCell<OperationState>| op.borrow_mut().marked.push(node));
}

/// Counts support counts that fell, for the trace event that reports them.
pub(crate) fn count_falls(falls: u64) {
    let _ = OP.try_with(|op: &RefCell<OperationState>| op.borrow_mut().falls += falls);
}

/// The falls this thread's operation has counted so far.
#[cfg(test)]
pub(crate) fn falls() -> u64 {
    OP.with(|op: &RefCell<OperationState>| op.borrow().falls)
}

/// Counts a rise and the nodes its walk visited, for the same event.
pub(crate) fn count_rise(walked: usize) {
    let _ = OP.try_with(|op: &RefCell<OperationState>| {
        let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
        op.rises += 1;
        op.rise_walked += walked as u64;
        op.rise_most = op.rise_most.max(walked as u64);
    });
}

/// Makes `node` a candidate for the operation's trials.
pub(crate) fn note_candidate(node: NodeRef) {
    let mut node: Option<NodeRef> = Some(node);
    let now: bool = OP
        .try_with(|op: &RefCell<OperationState>| {
            let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
            op.noted += 1;
            op.candidates.extend(node.take());
            op.depth == 0 && !op.running
        })
        .unwrap_or(false);
    if now {
        run();
    }
    if let Some(node) = node {
        crate::engine::lifetime::support::trial::trials(vec![node]);
    }
}

/// Holds `keep` until the operation under way ends, so it is never dropped under a caller's lock;
/// returns it when no operation is under way.
pub(crate) fn keep_to_end(keep: Vec<NodeRef>) -> Option<Vec<NodeRef>> {
    let mut keep: Option<Vec<NodeRef>> = Some(keep);
    let _ = OP.try_with(|op: &RefCell<OperationState>| {
        let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
        if (op.depth > 0 || op.running)
            && let Some(keep) = keep.take()
        {
            op.drop_after_unlock.extend(keep);
        }
    });
    keep
}

/// What the loop below does next, in order: references go first, then settling, then trials, which
/// need the counts settled, and resumptions last, so that a node freed meanwhile gets no task.
enum NextLoopStep {
    Drop(Vec<NodeRef>),
    Settle(Vec<(NodeRef, bool)>),
    Trials(Vec<NodeRef>),
    Resume(Vec<WeakNodeRef>),
    Lift(Vec<WeakNodeRef>),
}

/// Settles, tries and resumes until nothing is left; references are dropped outside any lock.
fn run() {
    let entered: bool = OP
        .try_with(|op: &RefCell<OperationState>| {
            let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
            if op.running {
                false
            } else {
                op.running = true;
                true
            }
        })
        .unwrap_or(false);
    if !entered {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            let _ = OP.try_with(|op: &RefCell<OperationState>| op.borrow_mut().running = false);
        }
    }
    let _reset: Reset = Reset;
    loop {
        let next: Option<NextLoopStep> = OP
            .try_with(|op: &RefCell<OperationState>| {
                let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
                if !op.drop_after_unlock.is_empty() {
                    Some(NextLoopStep::Drop(std::mem::take(&mut op.drop_after_unlock)))
                } else if !op.settles.is_empty() {
                    Some(NextLoopStep::Settle(std::mem::take(&mut op.settles)))
                } else if !op.candidates.is_empty() {
                    Some(NextLoopStep::Trials(std::mem::take(&mut op.candidates)))
                } else if !op.resumes.is_empty() {
                    Some(NextLoopStep::Resume(std::mem::take(&mut op.resumes)))
                } else if !op.marked.is_empty() {
                    Some(NextLoopStep::Lift(std::mem::take(&mut op.marked)))
                } else {
                    None
                }
            })
            .ok()
            .flatten();
        match next {
            None => break,
            Some(NextLoopStep::Drop(keep)) => drop(keep),
            Some(NextLoopStep::Settle(settles)) => {
                let mut reached: Vec<(NodeRef, bool)> = Vec::new();
                let mut candidates: Vec<NodeRef> = Vec::new();
                for (node, fell) in settles {
                    if crate::engine::lifetime::support::counts::settle_one(&node, fell, &mut reached) {
                        candidates.push(node);
                    }
                }
                let _ = OP.try_with(|op: &RefCell<OperationState>| {
                    let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
                    op.settles.append(&mut reached);
                    op.noted += candidates.len() as u64;
                    op.candidates.append(&mut candidates);
                });
            }
            Some(NextLoopStep::Trials(candidates)) => crate::engine::lifetime::support::trial::trials(candidates),
            Some(NextLoopStep::Resume(resumes)) => {
                for weak in resumes {
                    if let Some(node) = weak.upgrade() {
                        crate::engine::protocol::after_unlock::resume(&node);
                    }
                }
            }
            Some(NextLoopStep::Lift(marked)) => crate::engine::lifetime::support::marks::lift_marks(marked),
        }
    }
    let (falls, noted, rises, rise_walked, rise_most): (u64, u64, u64, u64, u64) = OP
        .try_with(|op: &RefCell<OperationState>| {
            let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
            (
                std::mem::take(&mut op.falls),
                std::mem::take(&mut op.noted),
                std::mem::take(&mut op.rises),
                std::mem::take(&mut op.rise_walked),
                std::mem::take(&mut op.rise_most),
            )
        })
        .unwrap_or_default();
    if falls > 0 || rises > 0 {
        crate::engine::diag::falls(falls, noted, rises, rise_walked, rise_most);
    }
}

/// Starts `node` again once the current operation has dropped what it released: no creator gates
/// it now (spec §7.2, Creator order).
pub(crate) fn defer_resume(node: &NodeRef) {
    let weak: WeakNodeRef = std::sync::Arc::downgrade(node);
    let queued: bool = OP
        .try_with(|op: &RefCell<OperationState>| {
            let mut op: std::cell::RefMut<'_, OperationState> = op.borrow_mut();
            op.resumes.push(weak);
            op.depth == 0 && !op.running
        })
        .unwrap_or(false);
    if queued {
        run();
    }
}
