// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support's counts and flags: whether support reaches a node and whether it blocks its children, and settling,
//! which brings its flags in line with its counts and counts the change on what its edges reach (spec §10.1, §10.2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::header::Header;

use crate::engine::graph::node::{AnyNode, ChangeSender, NodeRef, WeakNodeRef};

use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, INFLIGHT, LOOPED, SUPPORTED};
use crate::engine::lifetime::support::rise::flag_if_claimed;
use crate::engine::lifetime::support::trial::trials;
use crate::engine::lifetime::support::{OWED_FALL, OWED_SETTLE, RISING};
use crate::engine::sync::AtomicU64;

/// A signed count kept in an atomic word; a decrement may land before the increment it undoes.
pub(super) fn count(cell: &AtomicU64) -> i64 {
    cell.load(Ordering::SeqCst) as i64
}

pub(super) fn add(cell: &AtomicU64, delta: i64) {
    cell.fetch_add(delta as u64, Ordering::SeqCst);
}

pub(super) fn flags_of(header: &Header) -> u32 {
    header.lifetime.support_flags.load(Ordering::SeqCst)
}

/// Whether `header`'s node is an anchor: not a ghost, with an anchoring outside handle.
pub(crate) fn is_anchor(header: &Header) -> bool {
    !header.is_ghost() && header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0
}

/// Whether the node may lie on a support loop.
pub(super) fn looped(header: &Header) -> bool {
    flags_of(header) & LOOPED == LOOPED
}

/// Whether support reaches the node, and whether it blocks its children, from its counts now; the
/// fence makes one of two threads that each change a count and then derive see both changes.
pub(super) fn derive_support_flags(header: &Header) -> (bool, bool) {
    crate::engine::sync::fence(Ordering::SeqCst);
    derive_support_flags_fenced(header)
}

/// `derive` for a caller that has fenced already.
pub(super) fn derive_support_flags_fenced(header: &Header) -> (bool, bool) {
    let ghost: bool = header.is_ghost();
    let anchored: bool = !ghost && header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0;
    let scoped: bool = header.lifetime.scoped.load(Ordering::SeqCst);
    let blocked: bool = count(&header.lifetime.blocking_parents) > 0;
    let live: bool = !ghost && (anchored || (!scoped && !blocked && count(&header.lifetime.support_edges) > 0));
    (live, !anchored && (scoped || blocked))
}

/// Whether the node's flags lag its counts, read after the change that asks.
pub(super) fn flags_lag_counts(header: &Header) -> bool {
    crate::engine::sync::fence(Ordering::SeqCst);
    let flags: u32 = flags_of(header);
    let (live, blocks): (bool, bool) = derive_support_flags_fenced(header);
    live != (flags & SUPPORTED != 0) || blocks != (flags & BLOCKS != 0)
}

/// Whether the node's state is behind its count: a crossing up counted and not made yet.
pub(super) fn crossing_up_pending(header: &Header) -> bool {
    crate::engine::sync::fence(Ordering::SeqCst);
    flags_of(header) & SUPPORTED == 0 && derive_support_flags_fenced(header).0
}

/// Settles `node` on this thread now; what that reaches is settled in its operation.
pub(super) fn settle_now(node: &NodeRef, fell: bool) {
    let mut reached: Vec<(NodeRef, bool)> = Vec::new();
    let candidate: bool = settle_one(node, fell, &mut reached);
    for (after, fell) in reached {
        settle_later(after, fell);
    }
    if candidate {
        crate::engine::lifetime::op::note_candidate(node.clone());
    }
}

/// Records that `node`'s last anchor fell. A node that stays supported and lies on no loop needs
/// nothing more; one on a loop may now be held only by the loop, so it is settled (spec §10.1).
pub(crate) fn note_last_anchor_fell(node: NodeRef) {
    crate::engine::lifetime::op::count_falls(1);
    let header: &Header = node.header();
    if !flags_lag_counts(header) && !looped(header) {
        // A fall that changes nothing still warns of a memo support keeps running unread.
        check_unread(&*node);
        return;
    }
    settle_later(node, true);
}

/// Settles `node` in this thread's operation, or here while the thread shuts down.
pub(crate) fn settle_later(node: NodeRef, fell: bool) {
    if let Some((node, fell)) = crate::engine::lifetime::op::settle_later(node, fell) {
        let mut stack: Vec<(NodeRef, bool)> = vec![(node, fell)];
        let mut candidates: Vec<NodeRef> = Vec::new();
        while let Some((node, fell)) = stack.pop() {
            if settle_one(&node, fell, &mut stack) {
                candidates.push(node);
            }
        }
        if !candidates.is_empty() {
            trials(candidates);
        }
    }
}

/// Brings `node`'s flags in line with its counts, appending the nodes whose counts that changed;
/// true if a fall left it supported on a possible loop with nothing outside every loop counting it.
pub(crate) fn settle_one(node: &NodeRef, fell: bool, reached: &mut Vec<(NodeRef, bool)>) -> bool {
    let header: &Header = node.header();
    let mut change: SelfReferenceChange = SelfReferenceChange::default();
    {
        let mut sched: SchedulingLockGuard<'_> = header.lock_scheduling();
        if sched.claim.is_some() {
            // Its trial settles it when it lets go of its claim.
            sched.owed_to_trial |= OWED_SETTLE | if fell { OWED_FALL } else { 0 };
            return false;
        }
        loop {
            let (live, blocks): (bool, bool) = derive_support_flags(header);
            if !apply(node, &mut sched, live, blocks, reached) {
                break;
            }
        }
        match_self_reference(node, &mut change);
    }
    change.finish(header);
    fell && flags_of(header) & (SUPPORTED | LOOPED) == SUPPORTED | LOOPED && !is_anchor(header)
}

/// What settling changed of a node's self-reference, reported once its lock is released.
#[derive(Default)]
pub(super) struct SelfReferenceChange {
    held: bool,
    released: Option<NodeRef>,
}

impl SelfReferenceChange {
    pub(super) fn finish(self, header: &Header) {
        if self.held {
            crate::engine::diag::support_held(header.site);
        }
        if let Some(me) = self.released {
            crate::engine::diag::support_released(header.site);
            drop(crate::engine::lifetime::op::keep_to_end(vec![me]));
        }
    }
}

/// Takes or drops support's self-reference to match the node's flags; under its scheduling lock.
pub(super) fn match_self_reference(node: &NodeRef, change: &mut SelfReferenceChange) {
    let header: &Header = node.header();
    if !header.lifetime.supportable {
        return;
    }
    let want: bool = flags_of(header) & SUPPORTED != 0 && !header.lifetime.scoped.load(Ordering::SeqCst);
    let mut slot: crate::engine::sync::MutexGuard<'_, Option<NodeRef>> = header.lifetime.support.lock();
    if want && slot.is_none() && !header.is_ghost() {
        *slot = Some(node.clone());
        change.held = true;
    } else if !want && slot.is_some() {
        change.released = slot.take();
    }
}

/// Sets the node's flags to `live` and `blocks`, counting the change on every node its edges reach;
/// false if they were so already. Under its scheduling lock, so a new edge reads the flags as they are.
pub(super) fn apply(
    node: &NodeRef,
    sched: &mut SchedulingLockGuard<'_>,
    live: bool,
    blocks: bool,
    reached: &mut Vec<(NodeRef, bool)>,
) -> bool {
    let header: &Header = node.header();
    let flags: u32 = flags_of(header);
    let (was_live, was_blocking): (bool, bool) = (flags & SUPPORTED != 0, flags & BLOCKS != 0);
    if live == was_live && blocks == was_blocking {
        return false;
    }
    let first: usize = reached.len();
    if live != was_live {
        if live {
            header.lifetime.support_flags.fetch_or(SUPPORTED, Ordering::SeqCst);
        } else {
            header.lifetime.support_flags.fetch_and(!SUPPORTED, Ordering::SeqCst);
        }
        let delta: i64 = if live { 1 } else { -1 };
        let before: usize = reached.len();
        for child in sched.children() {
            add(&child.header().lifetime.support_edges, delta);
            reached.push((child, !live));
        }
        for member in sched.creations() {
            let had: bool = flags_of(member.header()) & BY_CREATOR != 0;
            if had != live {
                if live {
                    member.header().lifetime.support_flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
                } else {
                    member.header().lifetime.support_flags.fetch_and(!BY_CREATOR, Ordering::SeqCst);
                }
                add(&member.header().lifetime.support_edges, delta);
                reached.push((member.clone(), !live));
            }
        }
        if sched.registered {
            for target in header.write_targets().iter().filter_map(WeakNodeRef::upgrade) {
                add(&target.header().lifetime.support_edges, delta);
                reached.push((target, !live));
            }
        }
        if live {
            // H1 of `docs/tla/Lifetimes.tla`: the increments are made under this lock; a claimed target's trial
            // learns of its own.
            crate::engine::sync::fence(Ordering::SeqCst);
            for (after, _) in &reached[before..] {
                flag_if_claimed(after.header());
            }
        } else {
            crate::engine::lifetime::op::count_falls((reached.len() - before) as u64);
        }
    }
    if blocks != was_blocking {
        if blocks {
            header.lifetime.support_flags.fetch_or(BLOCKS, Ordering::SeqCst);
        } else {
            header.lifetime.support_flags.fetch_and(!BLOCKS, Ordering::SeqCst);
        }
        let delta: i64 = if blocks { 1 } else { -1 };
        for child in sched.children() {
            add(&child.header().lifetime.blocking_parents, delta);
            reached.push((child, false));
        }
    }
    if live && !was_live {
        // A crossing up that leaves a node it reaches still down marks its node until that cascade is
        // done, so a rise walks below it only then (spec §10.1).
        crate::engine::sync::fence(Ordering::SeqCst);
        let behind: bool = reached[first..].iter().any(|(after, _): &(NodeRef, bool)| {
            let below: &Header = after.header();
            !below.lifetime.scoped.load(Ordering::SeqCst) && flags_of(below) & SUPPORTED == 0
        });
        if behind {
            header.lifetime.support_flags.fetch_or(INFLIGHT, Ordering::SeqCst);
            crate::engine::lifetime::op::note_marked(Arc::downgrade(node));
        }
    }
    true
}

/// Whether support currently holds the node.
pub(crate) fn is_held(header: &Header) -> bool {
    header.lifetime.support.lock().is_some()
}

/// Warns if support keeps the node running as a memo that nothing reads; for when it loses a reader.
pub(crate) fn check_unread(node: &dyn AnyNode) {
    let header: &Header = node.header();
    // A node support cannot hold is never such a memo, and is answered without a lock (spec §10.1).
    if !header.lifetime.supportable {
        return;
    }
    if let Some(site) = unread(node) {
        crate::engine::diag::unread_memo(site);
    }
}

/// The site of a memo that support keeps running though nothing reads it, for the warning.
pub(super) fn unread(node: &dyn AnyNode) -> Option<&'static crate::Site> {
    let header: &Header = node.header();
    if node.is_effect()
        || !header.write_targets().is_empty()
        || header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0
        || header.lifetime.captured.load(Ordering::SeqCst) > 0
        || !is_held(header)
    {
        return None;
    }
    let readers: bool = header.changes.lock().as_ref().is_some_and(|sender: &ChangeSender| sender.receiver_count() > 0);
    (!readers && !header.lock_scheduling().has_subscribers()).then_some(header.site)
}
