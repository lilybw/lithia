// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The rise side of support: an anchor on a node that is not in line, or has one below it that lags, brings them in
//! line before the handle returns (spec §10.1).

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{crossing_up_pending, flags_of, note_last_anchor_fell, settle_now};
use crate::engine::lifetime::support::flags::{INFLIGHT, SUPPORTED};
use crate::engine::lifetime::support::marks::lift;
use crate::engine::sync::seq_cst_handshake;

/// Counts `count` more anchors in `lifetime`, `node`'s, and returns once the node and what lags below it are in line
/// (spec §10.1).
pub(crate) fn add_anchors(lifetime: &Lifetime, count: usize, node: impl FnOnce() -> NodeRef) {
    // The first settles a node in line too: kept until it comes to rest alone, it may owe a run (spec §7.2).
    if lifetime.anchors.fetch_add(count, Ordering::SeqCst) == 0 || !is_in_line(lifetime) {
        rise(&[node()]);
    }
}

/// Keeps `node`, which something else supported just now, supported until `let_rest` takes that back, without reaching it
/// (spec §10.5).
// Where a fall of it ends in between, the count stands and the node is unsupported, until the disposal that lost its parent,
// whatever reaches it next, or `let_rest` settles it.
pub(crate) fn keep_until_rest(node: &NodeRef) {
    node.lifetime().kept_until_rest.fetch_add(1, Ordering::SeqCst);
}

/// Whether a node just counted on is supported, and nothing below it may lag. If not, the caller raises it itself:
/// it never waits for another thread that does.
fn is_in_line(lifetime: &Lifetime) -> bool {
    seq_cst_handshake();
    flags_of(lifetime) & (SUPPORTED | INFLIGHT) == SUPPORTED
}

/// Takes back `count` of what kept `node` until it came to rest, whose last may let go of it.
pub(crate) fn let_rest(node: &NodeRef, count: u32) {
    if count == 0 {
        return;
    }
    let before: u32 = node.lifetime().kept_until_rest.fetch_sub(count, Ordering::SeqCst);
    if before == count {
        note_last_anchor_fell(node.clone());
    }
}

/// The rise side: brings each raised node in line, then walks down through supported nodes crossing each lagging one,
/// until a walk finds none (spec §10.1).
pub(crate) fn rise(raised: &[NodeRef]) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    raised.iter().for_each(settle_now);
    let walked: usize = rise_walk(raised);
    crate::engine::lifetime::op::count_rise(walked);
}

/// Walks from `raised`, crossing each lagging node it meets, and below a node only while it is supported and marked, as
/// another thread's cascade may not have come there yet; again until a pass crosses nothing (spec §10.1).
pub(super) fn rise_walk(raised: &[NodeRef]) -> usize {
    let mut walked: usize = 0;
    let mut next: Vec<NodeRef> = Vec::new();
    loop {
        let mut seen: BTreeSet<NodeId> = BTreeSet::new();
        let mut stack: Vec<NodeRef> = raised.to_vec();
        let mut marked: Vec<NodeRef> = Vec::new();
        let mut crossed: bool = false;
        while let Some(node) = stack.pop() {
            if !seen.insert(node.identity().id) {
                continue;
            }
            walked += 1;
            if crossing_up_pending(node.as_node()) {
                settle_now(&node);
                crossed = true;
            }
            // A supported node with one below it that lags is marked.
            if flags_of(node.lifetime()) & (SUPPORTED | INFLIGHT) != SUPPORTED | INFLIGHT {
                continue;
            }
            {
                let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
                out_edges(node.as_node(), &mut sched, &mut next);
            }
            stack.append(&mut next);
            marked.push(node);
        }
        if !crossed {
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
