// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support's counts and flags: whether support reaches a node and whether it blocks its children, and settling,
//! which brings its flags in line with its counts and counts the change on what its edges reach (spec §10.1, §10.2).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Waker;

use crate::engine::graph::ids::{self, Stamp};
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{AnyNode, ChangeSender, NodeRef, WeakNodeRef};

use crate::engine::graph::scheduling::{RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::lifetime::ending;
use crate::engine::lifetime::support::edges::{count_writer_edge, counted_children};
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, ENDS_WITH_NEXT_EMISSION, INFLIGHT, SUPPORTED};
use crate::engine::sync::AtomicU64;

/// A signed count kept in an atomic word; a decrement may land before the increment it undoes.
pub(in crate::engine::lifetime) fn count(cell: &AtomicU64) -> i64 {
    cell.load(Ordering::SeqCst) as i64
}

pub(in crate::engine::lifetime) fn add(cell: &AtomicU64, delta: i64) {
    cell.fetch_add(delta as u64, Ordering::SeqCst);
}

pub(in crate::engine::lifetime) fn flags_of(lifetime: &Lifetime) -> u32 {
    lifetime.support_flags.load(Ordering::SeqCst)
}

/// Whether support reaches the node, and whether it blocks its children, from its counts now; the
/// fence makes one of two threads that each change a count and then derive see both changes.
pub(super) fn derive_support_flags(node: &dyn AnyNode) -> (bool, bool) {
    crate::engine::sync::fence(Ordering::SeqCst);
    if node.visible_state().is_ghost() {
        return (support_edges_of(node) > 0, false);
    }
    let anchored: bool = node.lifetime().anchors.load(Ordering::SeqCst) > 0;
    let scoped: bool = node.lifetime().scoped.load(Ordering::SeqCst);
    let blocked: bool = count(&node.lifetime().blocking_parents) > 0;
    let live: bool = anchored || (!scoped && !blocked && support_edges_of(node) > 0);
    // Nothing reached one whose last emission went out: a handle taken since holds a constant, and none of its children.
    let is_over: bool = node.is_constant() && ending::last_emission_is_out(node.lifetime());
    (live, (!anchored || is_over) && (scoped || blocked))
}

/// The support edges into the node that count. A disposed node's body gives its outputs no value any more, so of
/// its own only the nodes that may write one of them still do (spec §10.4).
pub(super) fn support_edges_of(node: &dyn AnyNode) -> i64 {
    if node.visible_state().is_ghost() {
        node.lifetime().supporting_writers()
    } else {
        count(&node.lifetime().support_edges)
    }
}

/// Whether a node of the support flags `flags` is yet to be brought in line once something reaches it: support doesn't
/// hold it, or only until its next emission.
pub(super) fn lags_once_reached(flags: u32) -> bool {
    flags & (SUPPORTED | ENDS_WITH_NEXT_EMISSION) != SUPPORTED
}

/// Whether the node's flags lag its counts, read after the change that asks. One that ends with its next emission is in
/// line while nothing reaches it.
pub(super) fn flags_lag_counts(node: &dyn AnyNode) -> bool {
    let (live, blocks): (bool, bool) = derive_support_flags(node);
    let flags: u32 = flags_of(node.lifetime());
    let ends: bool = flags & ENDS_WITH_NEXT_EMISSION != 0;
    live == lags_once_reached(flags) || (blocks && !ends) != (flags & BLOCKS != 0)
}

/// Whether the node's state is behind its count: something reaches it, and it has not been brought in line yet.
pub(super) fn crossing_up_pending(node: &dyn AnyNode) -> bool {
    derive_support_flags(node).0 && lags_once_reached(flags_of(node.lifetime()))
}

/// Settles `node` on this thread now; what that reaches is settled in its operation.
pub(super) fn settle_now(node: &NodeRef) {
    let mut reached: Vec<NodeRef> = Vec::new();
    settle_one(node, &mut reached);
    reached.into_iter().for_each(settle_later);
}

/// Takes back an anchor in `lifetime`, `node`'s; the last may let go of the node (spec §10.1).
pub(crate) fn drop_anchor(lifetime: &Lifetime, node: impl FnOnce() -> NodeRef) {
    let before: usize = lifetime.anchors.fetch_sub(1, Ordering::SeqCst);
    debug_assert!(before > 0, "lithia: a handle dropped an anchor it did not hold");
    if before > 1 {
        return;
    }
    let node: NodeRef = node();
    if flags_lag_counts(node.as_node()) {
        settle_later(node);
    } else {
        // It still warns of a memo support keeps running unread.
        check_unread(&*node);
    }
}

/// Settles `node` in this thread's operation, or here while the thread shuts down.
pub(crate) fn settle_later(node: NodeRef) {
    let mut stack: Vec<NodeRef> = crate::engine::lifetime::op::settle_later(node).into_iter().collect();
    while let Some(node) = stack.pop() {
        settle_one(&node, &mut stack);
    }
}

/// Brings `node`'s flags in line with its counts, appending the nodes whose counts that changed.
pub(crate) fn settle_one(node: &NodeRef, reached: &mut Vec<NodeRef>) {
    let mut change: SelfReferenceChange = SelfReferenceChange::default();
    let mut told_of_the_mark: Vec<Waker> = Vec::new();
    let (ends, owed): (bool, Option<Stamp>) = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        let ends: bool = loop {
            let (live, blocks): (bool, bool) = derive_support_flags(node.as_node());
            let ends: bool = !live && ending::is_kept_for_its_last_emission(node.as_node(), &sched);
            // Below a scoped node that goes, it blocks its own children once it goes too.
            if apply(node, &mut sched, (live || ends, blocks && !ends), reached) {
                continue;
            }
            // Whoever changed a count after it was derived, and met the mark as it was, relies on it: derived again. The mark
            // changes nothing below: the node was supported, and blocked none of its children, all along.
            if !ending::set_mark(node.as_node(), &mut sched, ends) {
                break ends;
            }
            if ends {
                told_of_the_mark = ending::wakers_of_its_work(node.as_node(), &sched);
            }
        };
        match_self_reference(node, &mut change);
        (ends, take_owed_run(node.as_node(), &mut sched))
    };
    change.finish(node.as_node());
    if let Some(stamp) = owed {
        crate::engine::protocol::batch::record_owed_run(node, stamp);
    }
    told_of_the_mark.into_iter().for_each(Waker::wake);
    if ends {
        ending::settle_at_rest(node);
    }
}

/// What settling changed of a node's self-reference, reported once its lock is released.
#[derive(Default)]
struct SelfReferenceChange {
    held: bool,
    released: Option<NodeRef>,
}

impl SelfReferenceChange {
    fn finish(self, node: &dyn AnyNode) {
        if self.held {
            crate::engine::diag::support_held(node.identity().site);
        }
        if let Some(me) = self.released {
            crate::engine::diag::support_released(node.identity().site);
            drop(crate::engine::lifetime::op::keep_to_end(vec![me]));
        }
    }
}

/// Takes or drops support's self-reference to match the node's flags; under its scheduling lock.
fn match_self_reference(node: &NodeRef, change: &mut SelfReferenceChange) {
    if !node.lifetime().is_supportable() {
        return;
    }
    // A source without a body stays while a handle or a reader has it, and for its last emission.
    let want: bool = flags_of(node.lifetime()) & SUPPORTED != 0
        && !node.lifetime().scoped.load(Ordering::SeqCst)
        && (node.has_body() || ending::is_marked(node.lifetime()));
    let mut slot: crate::engine::sync::MutexGuard<'_, Option<NodeRef>> = node.lifetime().support.lock();
    if want && slot.is_none() && !node.visible_state().is_ghost() {
        *slot = Some(node.clone());
        change.held = true;
    } else if !want && slot.is_some() {
        change.released = slot.take();
    }
}

/// Sets the node's flags to what its counts said, counting the change on every node its edges reach, unless it is to fall and
/// something reaches it by now; false if they were so already. Under its scheduling lock, so a new edge reads the flags as they are.
pub(super) fn apply(
    node: &NodeRef,
    sched: &mut SchedulingLockGuard<'_>,
    (live, blocks): (bool, bool),
    reached: &mut Vec<NodeRef>,
) -> bool {
    let flags: u32 = flags_of(node.lifetime());
    let (was_live, was_blocking): (bool, bool) = (flags & SUPPORTED != 0, flags & BLOCKS != 0);
    if live == was_live && blocks == was_blocking {
        return false;
    }
    let first: usize = reached.len();
    if live != was_live {
        if live {
            // Marked at once, for the rises that meet it before what it reaches is counted.
            node.lifetime().support_flags.fetch_or(SUPPORTED | INFLIGHT, Ordering::SeqCst);
        } else {
            node.lifetime().support_flags.fetch_and(!SUPPORTED, Ordering::SeqCst);
            // A rise that found it supported until now has its handle: the node stays so, before anything below it falls.
            if derive_support_flags(node.as_node()).0 {
                node.lifetime().support_flags.fetch_or(SUPPORTED, Ordering::SeqCst);
                return true;
            }
        }
        let delta: i64 = if live { 1 } else { -1 };
        for child in counted_children(node.as_node(), sched) {
            add(&child.lifetime().support_edges, delta);
            reached.push(child);
        }
        for member in sched.creations() {
            if live {
                member.lifetime().support_flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
            } else {
                member.lifetime().support_flags.fetch_and(!BY_CREATOR, Ordering::SeqCst);
            }
            add(&member.lifetime().support_edges, delta);
            reached.push(member.clone());
        }
        if sched.registered {
            for target in node.write_targets().iter().filter_map(WeakNodeRef::upgrade) {
                count_writer_edge(target.lifetime(), delta);
                reached.push(target);
            }
        }
    }
    if blocks != was_blocking {
        if blocks {
            node.lifetime().support_flags.fetch_or(BLOCKS, Ordering::SeqCst);
        } else {
            node.lifetime().support_flags.fetch_and(!BLOCKS, Ordering::SeqCst);
        }
        let delta: i64 = if blocks { 1 } else { -1 };
        for child in counted_children(node.as_node(), sched) {
            add(&child.lifetime().blocking_parents, delta);
            reached.push(child);
        }
    }
    if live && !was_live {
        unmark_unless_ahead(node, &reached[first..]);
    }
    true
}

/// Leaves `node`, just brought in line, `INFLIGHT` if a node of `below`, what its edges reach, is behind it or is itself so,
/// until that cascade is done: a rise walks below it only then (spec §10.1). Under its scheduling lock.
fn unmark_unless_ahead(node: &NodeRef, below: &[NodeRef]) {
    crate::engine::sync::fence(Ordering::SeqCst);
    let behind: bool = below.iter().any(|after: &NodeRef| {
        let flags: u32 = flags_of(after.lifetime());
        !after.lifetime().scoped.load(Ordering::SeqCst) && (lags_once_reached(flags) || flags & INFLIGHT != 0)
    });
    if behind {
        crate::engine::lifetime::op::note_marked(Arc::downgrade(node));
    } else {
        node.lifetime().support_flags.fetch_and(!INFLIGHT, Ordering::SeqCst);
    }
}

/// Whether an anchor, a capture, a child or support reaches the node; under its scheduling lock. What only keeps it until
/// it comes to rest doesn't: one its creator let go of runs on no last item (spec §7.2, Creator order).
pub(crate) fn is_reached(node: &dyn AnyNode, sched: &SchedulingState) -> bool {
    let lifetime: &Lifetime = node.lifetime();
    lifetime.anchors.load(Ordering::SeqCst) != 0
        || lifetime.captured.load(Ordering::SeqCst) != 0
        || sched.has_subscribers()
        || is_held(lifetime)
}

/// Takes the run the node owes, if something reaches it again, as a change at the stamp returned, which a run started
/// from now on has seen; under its scheduling lock (spec §7.2, Creator order).
fn take_owed_run(node: &dyn AnyNode, sched: &mut SchedulingState) -> Option<Stamp> {
    if !sched.run_state().is_some_and(|runs: &RunSchedule| runs.owes_a_run) || !is_reached(node, sched) {
        return None;
    }
    sched.body_run_state().owes_a_run = false;
    Some(ids::next_stamp())
}

/// Whether support currently holds the node.
pub(crate) fn is_held(lifetime: &Lifetime) -> bool {
    lifetime.support.lock().is_some()
}

/// Warns if support keeps the node running as a memo that nothing reads; for when it loses a reader.
pub(crate) fn check_unread(node: &dyn AnyNode) {
    // A node support cannot hold is never such a memo, and is answered without a lock (spec §10.1).
    if !node.lifetime().is_supportable() {
        return;
    }
    if let Some(site) = unread(node) {
        crate::engine::diag::unread_memo(site);
    }
}

/// The site of a memo that support keeps running though nothing reads it, for the warning.
pub(super) fn unread(node: &dyn AnyNode) -> Option<&'static crate::Site> {
    if node.is_effect()
        || !node.write_targets().is_empty()
        || node.lifetime().anchors.load(Ordering::SeqCst) > 0
        || node.lifetime().captured.load(Ordering::SeqCst) > 0
        || !is_held(node.lifetime())
        // One that ends with its next emission, or as its block does, isn't kept to be read.
        || ending::may_end_at_rest(node.lifetime())
    {
        return None;
    }
    let readers: bool =
        node.visible_state().changes.lock().as_ref().is_some_and(|sender: &ChangeSender| sender.receiver_count() > 0);
    (!readers && !node.scheduling().lock().has_subscribers()).then_some(node.identity().site)
}
