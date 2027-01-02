// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support's counts and flags: whether support reaches a node and whether it blocks its children, and settling,
//! which brings its flags in line with its counts and counts the change on what its edges reach (spec §10.1, §10.2).

use std::sync::atomic::Ordering;
use std::task::Waker;

use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::ending;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support::edges::{counted_children, creation_lost, writes_no_more};
use crate::engine::lifetime::support::flags::{
    BLOCKS, ENDS_WITH_NEXT_EMISSION, HANDLES_WATCHED, LAST_EMISSION_OUT, SUPPORTED,
};
use crate::engine::sync::{AtomicU64, seq_cst_handshake};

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

/// Whether something holds the node up, from its counts now; the fence makes one of two threads that each change a count
/// and then ask see both changes. A disposed node's body gives its outputs no value any more, so of its own only the nodes
/// that may write one of them still do (spec §10.4).
pub(super) fn is_live(node: &dyn AnyNode) -> bool {
    crate::engine::sync::fence(Ordering::SeqCst);
    let lifetime: &Lifetime = node.lifetime();
    if node.visible_state().is_ghost() {
        return lifetime.supporting_writers() > 0;
    }
    lifetime.anchors.load(Ordering::SeqCst) > 0 || (!blocks_once_over(lifetime) && count(&lifetime.support_edges) > 0)
}

/// Whether the node keeps its children from running once it ends: it is scoped, or was kept from running (spec §10.2).
fn blocks_once_over(lifetime: &Lifetime) -> bool {
    lifetime.scoped.load(Ordering::SeqCst) || count(&lifetime.blocking_parents) > 0
}

/// Whether the node has ended, for good: nothing holds it up, and it runs no more (spec §10.1).
#[inline]
pub(crate) fn has_ended(lifetime: &Lifetime) -> bool {
    flags_of(lifetime) & SUPPORTED == 0
}

/// Counts `count` more anchors in `lifetime`, `node`'s, and then looks at it: one that was to end with its next emission
/// goes on, unless that is out, and one that has ended stays so (spec §10.1).
pub(crate) fn add_anchors(lifetime: &Lifetime, count: usize, node: impl FnOnce() -> NodeRef) {
    let before: usize = lifetime.anchors.fetch_add(count, Ordering::SeqCst);
    seq_cst_handshake();
    let looked_for: u32 = if before == 0 { ENDS_WITH_NEXT_EMISSION | HANDLES_WATCHED } else { ENDS_WITH_NEXT_EMISSION };
    if flags_of(lifetime) & looked_for != 0 {
        let _op: Operation = op::enter();
        let mut reached: Vec<NodeRef> = Vec::new();
        settle_one(&node(), &mut reached);
        reached.into_iter().for_each(settle_later);
    }
}

/// Takes back an anchor in `lifetime`, `node`'s; the last may let go of the node (spec §10.1).
pub(crate) fn drop_anchor(lifetime: &Lifetime, node: impl FnOnce() -> NodeRef) {
    let before: usize = lifetime.anchors.fetch_sub(1, Ordering::SeqCst);
    debug_assert!(before > 0, "lithia: a handle dropped an anchor it did not hold");
    if before > 1 {
        return;
    }
    let node: NodeRef = node();
    if !is_live(node.as_node()) {
        settle_later(node);
    }
}

/// Settles `node` in this thread's operation, or here while the thread shuts down.
pub(crate) fn settle_later(node: NodeRef) {
    let mut stack: Vec<NodeRef> = op::settle_later(node).into_iter().collect();
    while let Some(node) = stack.pop() {
        settle_one(&node, &mut stack);
    }
}

/// Brings `node` in line with its counts, appending the nodes whose counts that changed: it goes on, or is to end with its
/// next emission, or ends here (spec §10.1).
pub(crate) fn settle_one(node: &NodeRef, reached: &mut Vec<NodeRef>) {
    let lifetime: &Lifetime = node.lifetime();
    let mut change: SelfReferenceChange = SelfReferenceChange::default();
    let mut told_of_the_mark: Vec<Waker> = Vec::new();
    let mut settled: Settled = Settled::GoesOn;
    {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        if node.visible_state().is_ghost() {
            support_as_a_ghost(node.as_node(), &mut sched, reached);
        } else if has_ended(lifetime) {
            return;
        } else {
            lifetime.support_flags.fetch_and(!HANDLES_WATCHED, Ordering::SeqCst);
            loop {
                let live: bool = is_live(node.as_node());
                let ends_later: bool = !live && ending::is_kept_for_its_last_emission(node.as_node(), &sched);
                if live || ends_later {
                    settled = if ends_later { Settled::EndsLater } else { Settled::GoesOn };
                    // Whoever changed a count after it was read, and met the mark as it was, relies on it: read again.
                    if !ending::set_mark(node.as_node(), &mut sched, ends_later) {
                        break;
                    }
                    if ends_later {
                        told_of_the_mark = ending::wakers_of_its_work(node.as_node(), &sched);
                    }
                    continue;
                }
                // A handle that comes once this is set waits for the lock, and finds the node over; one before is read now.
                if lifetime.support_flags.fetch_or(HANDLES_WATCHED, Ordering::SeqCst) & HANDLES_WATCHED == 0 {
                    continue;
                }
                settled = end(node.as_node(), &mut sched, reached);
                break;
            }
        }
        match_self_reference(node, &mut change);
    }
    change.finish(node.as_node());
    told_of_the_mark.into_iter().for_each(Waker::wake);
    match settled {
        Settled::GoesOn => {}
        Settled::EndsLater => ending::settle_at_rest(node),
        Settled::EndedAtRest => writes_no_more(node.as_node()),
        Settled::Ended => ending::stop(node),
    }
}

/// How settling left a node.
pub(in crate::engine::lifetime) enum Settled {
    /// It is held up, or ended before.
    GoesOn,
    /// It ends with its next emission, or as its work is over.
    EndsLater,
    /// It has ended and has nothing to stop: merely nothing holds it up any more, and its value stays for what reads it.
    EndedAtRest,
    /// It has ended, and is to be stopped.
    Ended,
}

/// Ends `node`, locked as `sched`, for good: it supports nothing from here on, and keeps what depends on it from running if
/// it is scoped or was kept from running itself (spec §10.2).
pub(in crate::engine::lifetime) fn end(
    node: &dyn AnyNode,
    sched: &mut SchedulingLockGuard<'_>,
    reached: &mut Vec<NodeRef>,
) -> Settled {
    let lifetime: &Lifetime = node.lifetime();
    let blocks: bool = blocks_once_over(lifetime);
    let flags: u32 = lifetime.support_flags.fetch_and(!SUPPORTED, Ordering::SeqCst);
    if blocks {
        lifetime.support_flags.fetch_or(BLOCKS, Ordering::SeqCst);
    }
    count_change(node, sched, SUPPORTED, reached);
    if !blocks && flags & LAST_EMISSION_OUT == 0 {
        return Settled::EndedAtRest;
    }
    lifetime.constant.store(true, Ordering::SeqCst);
    Settled::Ended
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
            drop(op::keep_to_end(vec![me]));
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

/// Brings `node`, a ghost locked as `sched`, in line with its counts: what reads its outputs is supported while a node that
/// may write one of them is, and it blocks nothing.
fn support_as_a_ghost(node: &dyn AnyNode, sched: &mut SchedulingLockGuard<'_>, reached: &mut Vec<NodeRef>) {
    let before: u32 = node.lifetime().support_flags.fetch_and(!(SUPPORTED | BLOCKS), Ordering::SeqCst);
    if is_live(node) {
        node.lifetime().support_flags.fetch_or(SUPPORTED, Ordering::SeqCst);
    }
    count_change(node, sched, before, reached);
}

/// Counts what `node`'s flags changed since they were `before` on every node its edges reach. Under its scheduling lock, so
/// a new edge reads the flags as they are.
pub(super) fn count_change(
    node: &dyn AnyNode,
    sched: &mut SchedulingLockGuard<'_>,
    before: u32,
    reached: &mut Vec<NodeRef>,
) {
    let flags: u32 = flags_of(node.lifetime());
    let change_of = |flag: u32| -> i64 { i64::from(flags & flag != 0) - i64::from(before & flag != 0) };
    let (supports, blocks): (i64, i64) = (change_of(SUPPORTED), change_of(BLOCKS));
    if (supports, blocks) == (0, 0) {
        return;
    }
    for child in counted_children(node, sched) {
        add(&child.lifetime().support_edges, supports);
        add(&child.lifetime().blocking_parents, blocks);
        reached.push(child);
    }
    if supports < 0 {
        reached.extend(sched.creations().filter(|member: &&NodeRef| creation_lost(member.lifetime())).cloned());
    }
}
