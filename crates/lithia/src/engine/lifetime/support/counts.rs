// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support's counts and flags: whether support reaches a node and whether it blocks its children, and settling,
//! which brings its flags in line with its counts and counts the change on what its edges reach (spec §10.1, §10.2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::{self, Stamp};
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{AnyNode, ChangeSender, NodeRef, WeakNodeRef};

use crate::engine::graph::scheduling::{RunSchedule, SchedulingLockGuard, SchedulingState};
use crate::engine::lifetime::support::RISING;
use crate::engine::lifetime::support::edges::{count_writer_edge, counted_children};
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, INFLIGHT, SUPPORTED};
use crate::engine::sync::AtomicU64;

/// A signed count kept in an atomic word; a decrement may land before the increment it undoes.
pub(super) fn count(cell: &AtomicU64) -> i64 {
    cell.load(Ordering::SeqCst) as i64
}

pub(super) fn add(cell: &AtomicU64, delta: i64) {
    cell.fetch_add(delta as u64, Ordering::SeqCst);
}

pub(super) fn flags_of(lifetime: &Lifetime) -> u32 {
    lifetime.support_flags.load(Ordering::SeqCst)
}

/// Whether an outside handle anchors a node, or what keeps it until it comes to rest does (spec §10.5).
fn is_anchored(lifetime: &Lifetime) -> bool {
    has_outside_handles(lifetime) || lifetime.kept_until_rest.load(Ordering::SeqCst) > 0
}

/// Whether an outside handle anchors a node, its rise under way or done.
pub(super) fn has_outside_handles(lifetime: &Lifetime) -> bool {
    lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0
}

/// Whether support reaches the node, and whether it blocks its children, from its counts now; the
/// fence makes one of two threads that each change a count and then derive see both changes.
pub(super) fn derive_support_flags(node: &dyn AnyNode) -> (bool, bool) {
    crate::engine::sync::fence(Ordering::SeqCst);
    if node.visible_state().is_ghost() {
        return (support_edges_of(node) > 0, false);
    }
    let anchored: bool = is_anchored(node.lifetime());
    let scoped: bool = node.lifetime().scoped.load(Ordering::SeqCst);
    let blocked: bool = count(&node.lifetime().blocking_parents) > 0;
    let live: bool = anchored || (!scoped && !blocked && support_edges_of(node) > 0);
    (live, !anchored && (scoped || blocked))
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

/// Whether the node's flags lag its counts, read after the change that asks.
pub(super) fn flags_lag_counts(node: &dyn AnyNode) -> bool {
    let (live, blocks): (bool, bool) = derive_support_flags(node);
    let flags: u32 = flags_of(node.lifetime());
    live != (flags & SUPPORTED != 0) || blocks != (flags & BLOCKS != 0)
}

/// Whether the node's state is behind its count: a crossing up counted and not made yet.
pub(super) fn crossing_up_pending(node: &dyn AnyNode) -> bool {
    derive_support_flags(node).0 && flags_of(node.lifetime()) & SUPPORTED == 0
}

/// Settles `node` on this thread now; what that reaches is settled in its operation.
pub(super) fn settle_now(node: &NodeRef) {
    let mut reached: Vec<NodeRef> = Vec::new();
    settle_one(node, &mut reached);
    reached.into_iter().for_each(settle_later);
}

/// Records that `node`'s last anchor fell, which a node that stays supported needs nothing more for.
pub(crate) fn note_last_anchor_fell(node: NodeRef) {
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
    let owed: Option<Stamp> = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        while apply(node, &mut sched, derive_support_flags(node.as_node()), reached) {}
        match_self_reference(node, &mut change);
        take_owed_run(node.as_node(), &mut sched)
    };
    change.finish(node.as_node());
    if let Some(stamp) = owed {
        crate::engine::protocol::batch::record_owed_run(node, stamp);
    }
}

/// What settling changed of a node's self-reference, reported once its lock is released.
#[derive(Default)]
pub(super) struct SelfReferenceChange {
    held: bool,
    released: Option<NodeRef>,
}

impl SelfReferenceChange {
    pub(super) fn finish(self, node: &dyn AnyNode) {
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
pub(super) fn match_self_reference(node: &NodeRef, change: &mut SelfReferenceChange) {
    if !node.lifetime().supportable {
        return;
    }
    let want: bool = flags_of(node.lifetime()) & SUPPORTED != 0 && !node.lifetime().scoped.load(Ordering::SeqCst);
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
            let had: bool = flags_of(member.lifetime()) & BY_CREATOR != 0;
            if had != live {
                if live {
                    member.lifetime().support_flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
                } else {
                    member.lifetime().support_flags.fetch_and(!BY_CREATOR, Ordering::SeqCst);
                }
                add(&member.lifetime().support_edges, delta);
                reached.push(member.clone());
            }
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
        // A crossing up that leaves a node it reaches still down, or finds it marked, leaves its node marked until that
        // cascade is done, so a rise walks below it only then (spec §10.1).
        crate::engine::sync::fence(Ordering::SeqCst);
        let behind: bool = reached[first..].iter().any(|after: &NodeRef| {
            !after.lifetime().scoped.load(Ordering::SeqCst)
                && flags_of(after.lifetime()) & (SUPPORTED | INFLIGHT) != SUPPORTED
        });
        if behind {
            crate::engine::lifetime::op::note_marked(Arc::downgrade(node));
        } else {
            node.lifetime().support_flags.fetch_and(!INFLIGHT, Ordering::SeqCst);
        }
    }
    true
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
    if !node.lifetime().supportable {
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
        || is_anchored(node.lifetime())
        || node.lifetime().captured.load(Ordering::SeqCst) > 0
        || !is_held(node.lifetime())
    {
        return None;
    }
    let readers: bool =
        node.visible_state().changes.lock().as_ref().is_some_and(|sender: &ChangeSender| sender.receiver_count() > 0);
    (!readers && !node.scheduling().lock().has_subscribers()).then_some(node.identity().site)
}
