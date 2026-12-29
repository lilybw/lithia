// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support's marks: the loop marks a writer spreads up and down its edges, and the cascade mark a crossing up sets
//! while what it reaches lags, lifted once nothing below it does (spec §10.1).

use std::sync::atomic::Ordering;

use crate::engine::graph::node::{NodeRef, WeakNodeRef};

use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::support::counts::{derive_support_flags_fenced, flags_of};
use crate::engine::lifetime::support::flags::{CLAIMED, DOWNSTREAM_OF_TARGET, INFLIGHT, SUPPORTED};
use crate::engine::lifetime::support::rise::out_edges;

/// Lifts `node`'s mark if nothing its edges reach lags, is marked or is claimed by a trial, under its scheduling lock, so
/// no crossing of it marks it again meanwhile; true if it lifted it (spec §10.1).
// Marks on a loop can wait for each other, and one can stay above a claim after its trial: a rise then walks further
// than it needs to, and nothing else comes of it.
pub(super) fn lift(node: &NodeRef) -> bool {
    if flags_of(node.lifetime()) & INFLIGHT == 0 {
        return false;
    }
    let mut out: Vec<NodeRef> = Vec::new();
    let settled: bool = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        out_edges(node.as_node(), &mut sched, &mut out);
        crate::engine::sync::fence(Ordering::SeqCst);
        let settled: bool = out.iter().all(|after: &NodeRef| {
            let flags: u32 = flags_of(after.lifetime());
            flags & (INFLIGHT | CLAIMED) == 0
                && (flags & SUPPORTED != 0 || !derive_support_flags_fenced(after.as_node()).0)
        });
        if settled {
            node.lifetime().support_flags.fetch_and(!INFLIGHT, Ordering::SeqCst);
        }
        settled
    };
    // Dropped once the lock is released.
    drop(out);
    settled
}

/// Lifts the marks this thread's crossings set, once its cascades are done, the last set first; a lift
/// looks again at the marked nodes with edges into the node, whose marks waited for it (spec §10.1).
pub(crate) fn lift_marks(marked: Vec<WeakNodeRef>) {
    let mut stack: Vec<NodeRef> = marked.iter().filter_map(WeakNodeRef::upgrade).collect();
    while let Some(node) = stack.pop() {
        if !lift(&node) {
            continue;
        }
        let mut above: Vec<NodeRef> = Vec::new();
        if let Some(parents) = node.lock_parents()
            && let Some(parents) = parents.as_ref()
        {
            above.extend(parents.iter().cloned());
        }
        if let Some(creator) = node.lifetime().holder() {
            above.push(creator);
        }
        node.lifetime().live_writers_into(&mut above);
        stack.extend(above.into_iter().filter(|up: &NodeRef| flags_of(up.lifetime()) & INFLIGHT != 0));
    }
}

/// Sets `mark` on `from` and all it reaches down (`DOWNSTREAM_OF_TARGET`) or up (`UPSTREAM_OF_WRITER`) by parent and creation edges;
/// `done` once all it reaches is marked, so a spread meeting one under way walks on instead of trusting it.
pub(super) fn spread(from: &NodeRef, mark: u32, done: u32, seen: &mut Vec<NodeRef>) {
    let mut stack: Vec<(NodeRef, bool)> = vec![(from.clone(), false)];
    let mut next: Vec<NodeRef> = Vec::new();
    while let Some((node, finished)) = stack.pop() {
        if finished {
            node.lifetime().support_flags.fetch_or(done, Ordering::SeqCst);
            seen.push(node);
            continue;
        }
        if flags_of(node.lifetime()) & done != 0 {
            seen.push(node);
            continue;
        }
        // Set before the edges are read, under the lock a new child or creation reads it under.
        node.lifetime().support_flags.fetch_or(mark, Ordering::SeqCst);
        if mark == DOWNSTREAM_OF_TARGET {
            let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
            next.extend(sched.children());
            next.extend(sched.creations().cloned());
        } else {
            if let Some(parents) = node.lock_parents()
                && let Some(parents) = parents.as_ref()
            {
                next.extend(parents.iter().cloned());
            }
            if let Some(creator) = node.lifetime().holder() {
                next.push(creator);
            }
        }
        stack.push((node, true));
        stack.extend(next.drain(..).map(|after: NodeRef| (after, false)));
    }
}
