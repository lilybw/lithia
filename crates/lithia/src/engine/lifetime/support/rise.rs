// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The rise side of support: an anchor count rising from zero brings its node, and what lags below it, in line
//! before the handle returns, and waits for the trials its increments flagged (spec §10.1).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::scheduling::{self, SchedulingLockGuard};
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::RISING;
use crate::engine::lifetime::support::counts::{
    crossing_up_pending, flags_of, has_outside_handles, note_last_anchor_fell, settle_now,
};
use crate::engine::lifetime::support::flags::{CLAIMED, INFLIGHT, SUPPORTED};
use crate::engine::lifetime::support::marks::lift;
use crate::engine::lifetime::support::trial::Trial;
use crate::engine::sync::AtomicUsize;

crate::engine::sync::thread_local! {
    /// Trials this thread's increments flagged since its rise began; the rise waits for their carry-out.
    static FLAGGED: RefCell<Vec<Arc<Trial>>> = const { RefCell::new(Vec::new()) };
}

/// Counts `count` more anchors in `lifetime`, `node`'s, whose rise from zero brings the node and what lags below it in
/// line (spec §10.1).
pub(crate) fn add_anchors(lifetime: &Lifetime, count: usize, node: impl FnOnce() -> NodeRef) {
    count_handles(&lifetime.anchors, count, || rise(&[node()]));
}

/// Counts `count` more in `handles`, a node's or an output's. Leaving zero calls `rise`, and the handle is the caller's
/// once that has returned; an add onto a rise not done waits for it, so no caller holds a scheduling lock (spec §10.1).
pub(crate) fn count_handles(handles: &AtomicUsize, count: usize, rise: impl FnOnce()) {
    debug_assert!(!scheduling::holds_a_lock(), "lithia: a handle was made under a scheduling lock, which a rise takes");
    let mut seen: usize = handles.load(Ordering::SeqCst);
    loop {
        if seen == 0 {
            match handles.compare_exchange(0, count | RISING, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => {
                    rise();
                    handles.fetch_and(!RISING, Ordering::SeqCst);
                    return;
                }
                Err(now) => seen = now,
            }
            continue;
        }
        match handles.compare_exchange_weak(seen, seen + count, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => {
                while seen & RISING != 0 {
                    crate::engine::sync::yield_now();
                    seen = handles.load(Ordering::SeqCst);
                }
                return;
            }
            Err(now) => seen = now,
        }
    }
}

/// Keeps `node` supported as an anchor does until `let_rest` takes that back, without reaching it (spec §10.5).
pub(crate) fn keep_until_rest(node: &NodeRef) {
    let lifetime: &Lifetime = node.lifetime();
    lifetime.kept_until_rest.fetch_add(1, Ordering::SeqCst);
    let anchors: usize = lifetime.anchors.load(Ordering::SeqCst);
    if anchors == 0 || anchors & RISING != 0 {
        rise(std::slice::from_ref(node));
    }
}

/// Takes back `count` of what kept `node` until it came to rest, whose last may let go of it.
pub(crate) fn let_rest(node: &NodeRef, count: u32) {
    if count == 0 {
        return;
    }
    let before: u32 = node.lifetime().kept_until_rest.fetch_sub(count, Ordering::SeqCst);
    if before == count && !has_outside_handles(node.lifetime()) {
        note_last_anchor_fell(node.clone());
    }
}

/// The rise side: brings each raised node in line, waits for the trials its increments flagged, then
/// walks down through supported nodes crossing each lagging one, until a walk finds none (spec §10.1).
pub(super) fn rise(raised: &[NodeRef]) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    let _ = FLAGGED.try_with(|flagged: &RefCell<Vec<Arc<Trial>>>| flagged.borrow_mut().clear());
    // Pairs the increments with the claims a trial reads counts after.
    crate::engine::sync::fence(Ordering::SeqCst);
    for node in raised {
        flag_if_claimed(node.lifetime());
        settle_now(node, false);
    }
    wait_flagged();
    let walked: usize = rise_walk(raised);
    crate::engine::lifetime::op::count_rise(walked);
}

/// Nodes a rise's walk keeps inline before it spills into an ordered set.
pub(super) const SEEN_INLINE: usize = 32;

/// The nodes a walk has visited: a list it scans while short, an ordered set past `SEEN_INLINE`.
#[derive(Default)]
pub(super) struct Seen {
    few: smallvec::SmallVec<[NodeId; SEEN_INLINE]>,
    many: Option<BTreeSet<NodeId>>,
}

impl Seen {
    /// Records `id`; false if the walk visited it already.
    pub(super) fn insert(&mut self, id: NodeId) -> bool {
        if let Some(many) = self.many.as_mut() {
            return many.insert(id);
        }
        if self.few.contains(&id) {
            return false;
        }
        if self.few.len() < SEEN_INLINE {
            self.few.push(id);
        } else {
            let mut many: BTreeSet<NodeId> = self.few.drain(..).collect();
            many.insert(id);
            self.many = Some(many);
        }
        true
    }
}

/// Walks from `raised`, crossing each lagging node it meets, or flagging the trial that claimed it, and below a node only
/// while it is supported and marked or claimed; again until a pass crosses nothing and flags no trial (spec §10.1).
pub(super) fn rise_walk(raised: &[NodeRef]) -> usize {
    let mut walked: usize = 0;
    let mut next: Vec<NodeRef> = Vec::new();
    loop {
        let mut seen: Seen = Seen::default();
        let mut stack: Vec<NodeRef> = raised.to_vec();
        let mut marked: Vec<NodeRef> = Vec::new();
        let mut crossed: bool = false;
        while let Some(node) = stack.pop() {
            if !seen.insert(node.identity().id) {
                continue;
            }
            walked += 1;
            if crossing_up_pending(node.as_node()) {
                if !flag_if_claimed(node.lifetime()) {
                    settle_now(&node, false);
                }
                crossed = true;
            }
            // A supported node with one below it that lags is marked, or a trial has claimed one of the two.
            let flags: u32 = flags_of(node.lifetime());
            if flags & SUPPORTED == 0 || flags & (INFLIGHT | CLAIMED) == 0 {
                continue;
            }
            {
                let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
                out_edges(node.as_node(), &mut sched, &mut next);
            }
            stack.append(&mut next);
            marked.push(node);
        }
        let flagged: bool = wait_flagged();
        if !crossed && !flagged {
            // Any thread may lift a mark once nothing below it lags or is marked: the lowest first.
            for node in marked.iter().rev() {
                lift(node);
            }
            return walked;
        }
    }
}

/// Appends the nodes `node`'s edges reach that support can reach through them, so not scoped ones;
/// under its scheduling lock.
pub(super) fn out_edges(node: &dyn AnyNode, sched: &mut SchedulingLockGuard<'_>, out: &mut Vec<NodeRef>) {
    let from: usize = out.len();
    out.extend(sched.children());
    out.extend(sched.creations().cloned());
    if sched.registered {
        out.extend(node.write_targets().iter().filter_map(WeakNodeRef::upgrade));
    }
    let mut at: usize = from;
    while at < out.len() {
        if out[at].lifetime().scoped.load(Ordering::SeqCst) {
            out.swap_remove(at);
        } else {
            at += 1;
        }
    }
}

/// After an increment and a fence: if a trial has claimed the node, flags the trial, which then lets go of
/// nothing more and carries the increment out; a rise waits for that. True if it flagged one.
pub(super) fn flag_if_claimed(lifetime: &Lifetime) -> bool {
    if flags_of(lifetime) & CLAIMED == 0 {
        return false;
    }
    let trial: Option<Arc<Trial>> = lifetime.trial.lock().clone();
    let Some(trial) = trial else {
        return false;
    };
    trial.flagged.store(true, Ordering::SeqCst);
    let _ = FLAGGED.try_with(|flagged: &RefCell<Vec<Arc<Trial>>>| flagged.borrow_mut().push(trial));
    true
}

/// Waits until every trial this thread flagged has carried out its increments; true if there was one.
pub(super) fn wait_flagged() -> bool {
    let flagged: Vec<Arc<Trial>> = FLAGGED
        .try_with(|flagged: &RefCell<Vec<Arc<Trial>>>| std::mem::take(&mut *flagged.borrow_mut()))
        .unwrap_or_default();
    for trial in &flagged {
        while !trial.carried_out.load(Ordering::SeqCst) {
            crate::engine::sync::yield_now();
        }
    }
    !flagged.is_empty()
}
