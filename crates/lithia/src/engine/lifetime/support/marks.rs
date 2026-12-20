// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support's marks: the loop marks a writer spreads up and down its edges, and the cascade mark a crossing up sets
//! while what it reaches lags, lifted once nothing below it does (spec §10.1).

use std::sync::atomic::Ordering;

use crate::engine::graph::header::Header;

use crate::engine::graph::node::{NodeRef, WeakNodeRef};

use crate::engine::graph::sched::SchedGuard;
use crate::engine::lifetime::support::counts::{derive_now, flags_of};
use crate::engine::lifetime::support::flags::{ABOVE, INFLIGHT, LIVE};
use crate::engine::lifetime::support::rise::out_edges;

/// Lifts `node`'s mark if nothing its edges reach lags or is marked, under its scheduling lock, so no
/// crossing of it marks it again meanwhile; true if it lifted it (spec §10.1).
pub(super) fn lift(node: &NodeRef) -> bool {
    let header: &Header = node.header();
    if flags_of(header) & INFLIGHT == 0 {
        return false;
    }
    let mut out: Vec<NodeRef> = Vec::new();
    let settled: bool = {
        let mut sched: SchedGuard<'_> = header.lock_sched();
        out_edges(header, &mut sched, &mut out);
        crate::engine::sync::fence(Ordering::SeqCst);
        let settled: bool = out.iter().all(|after: &NodeRef| {
            let below: &Header = after.header();
            flags_of(below) & INFLIGHT == 0 && !(flags_of(below) & LIVE == 0 && derive_now(below).0)
        });
        if settled {
            header.lifetime.flags.fetch_and(!INFLIGHT, Ordering::SeqCst);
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
        let header: &Header = node.header();
        let mut above: Vec<NodeRef> = Vec::new();
        if let Some(parents) = header.parents.lock().as_ref() {
            above.extend(parents.iter().cloned());
        }
        if let Some(creator) = header.lifetime.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade) {
            above.push(creator);
        }
        above.extend(header.lifetime.writers.lock().iter().filter_map(WeakNodeRef::upgrade));
        stack.extend(above.into_iter().filter(|up: &NodeRef| flags_of(up.header()) & INFLIGHT != 0));
    }
}

/// Sets `mark` on `from` and all it reaches down (`ABOVE`) or up (`BELOW`) by parent and creation edges;
/// `done` once all it reaches is marked, so a spread meeting one under way walks on instead of trusting it.
pub(super) fn spread(from: &NodeRef, mark: u32, done: u32, seen: &mut Vec<NodeRef>) {
    let mut stack: Vec<(NodeRef, bool)> = vec![(from.clone(), false)];
    let mut next: Vec<NodeRef> = Vec::new();
    while let Some((node, finished)) = stack.pop() {
        let header: &Header = node.header();
        if finished {
            header.lifetime.flags.fetch_or(done, Ordering::SeqCst);
            seen.push(node);
            continue;
        }
        if flags_of(header) & done != 0 {
            seen.push(node);
            continue;
        }
        // Set before the edges are read, under the lock a new child or creation reads it under.
        header.lifetime.flags.fetch_or(mark, Ordering::SeqCst);
        if mark == ABOVE {
            let mut sched: SchedGuard<'_> = header.lock_sched();
            next.extend(sched.children());
            next.extend(sched.creations().cloned());
        } else {
            if let Some(parents) = header.parents.lock().as_ref() {
                next.extend(parents.iter().cloned());
            }
            if let Some(creator) = header.lifetime.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade) {
                next.push(creator);
            }
        }
        stack.push((node, true));
        stack.extend(next.drain(..).map(|after: NodeRef| (after, false)));
    }
}
