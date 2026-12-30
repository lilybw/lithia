// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The mark a crossing up sets on its node while what it reaches lags, lifted once nothing below it does (spec §10.1).

use std::sync::atomic::Ordering;

use crate::engine::graph::node::{NodeRef, WeakNodeRef};

use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::support::counts::{crossing_up_pending, flags_of};
use crate::engine::lifetime::support::flags::INFLIGHT;
use crate::engine::lifetime::support::rise::out_edges;

/// Lifts `node`'s mark if nothing its edges reach lags or is marked, under its scheduling lock, so no crossing of it
/// marks it again meanwhile; true if it lifted it (spec §10.1).
// Marks on a loop can wait for each other: a rise then walks further than it needs to, and nothing else comes of it.
pub(super) fn lift(node: &NodeRef) -> bool {
    if flags_of(node.lifetime()) & INFLIGHT == 0 {
        return false;
    }
    let mut out: Vec<NodeRef> = Vec::new();
    let settled: bool = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        out_edges(node.as_node(), &mut sched, &mut out);
        let settled: bool = out
            .iter()
            .all(|after: &NodeRef| !crossing_up_pending(after.as_node()) && flags_of(after.lifetime()) & INFLIGHT == 0);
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
