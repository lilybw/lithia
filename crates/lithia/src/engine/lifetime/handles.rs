// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How handles count towards their node's life: outside handles anchor it, captures count apart, and the handles a
//! `move` block took over count under its lease until it ends (spec §4.2, §10.1).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::NodeValue;
use crate::api::handle::NodeHandle;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::place::ValueLocation;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::expand::capture;

/// A lease shared by the handles one `move` block took over.
pub(crate) type SharedLease = Arc<Lease>;
/// How a handle counts: as an outside handle, or as a capture; a capture a `move` block took over
/// holds the block's lease, and counts as an outside handle once the block has ended (spec §4.2).
// A handle's own state, read and written only by whoever owns the handle.
#[allow(clippy::disallowed_types)]
pub(crate) struct HandleAnchoring {
    internal: std::sync::atomic::AtomicBool,
    lease: std::sync::OnceLock<SharedLease>,
}

impl HandleAnchoring {
    #[allow(clippy::disallowed_types)]
    pub(crate) fn new(internal: bool) -> HandleAnchoring {
        HandleAnchoring { internal: std::sync::atomic::AtomicBool::new(internal), lease: std::sync::OnceLock::new() }
    }
}

/// What a handle holds of its node: a place, or for a node's state or error, the node and an output's index.
pub(crate) trait Held {
    /// The header of the node that schedules it.
    fn header(&self) -> &Header;
    /// That node, type-erased.
    fn erased(&self) -> NodeRef;
}

impl<K: NodeValue> Held for ValueLocation<K> {
    fn header(&self) -> &Header {
        ValueLocation::header(self)
    }

    fn erased(&self) -> NodeRef {
        ValueLocation::erased(self)
    }
}

impl Held for NodeHandle {
    fn header(&self) -> &Header {
        self.0.header()
    }

    fn erased(&self) -> NodeRef {
        self.0.clone()
    }
}

/// Records a new handle: internal in capture mode, otherwise an outside handle.
pub(crate) fn count_new_handle<P: Held>(node: &P, writes: bool) -> bool {
    if capture::capture(writes, || node.erased()) {
        node.header().lifetime.captured.fetch_add(1, Ordering::SeqCst);
        return true;
    }
    anchor_outside(node, writes)
}

/// Counts an outside handle, which anchors its node unless it only reads a plain source node; returns false.
pub(crate) fn anchor_outside<P: Held>(node: &P, writes: bool) -> bool {
    // `writes` is false only for `Accessor` and a state or error reader, which anchor only a node with a body.
    if writes || node.header().has_body() {
        support::rise::add_anchors(node.header(), 1, || node.erased());
    }
    false
}

/// Records a node a body reaches by a field path, without a handle of its own.
pub(crate) fn record_field<P: Held>(node: &P, writes: bool) {
    let _ = capture::capture(writes, || node.erased());
}

/// Flags a handle a `move` body takes as internal, under the expansion's lease; its anchoring
/// count drops after creation.
pub(crate) fn take_moved<P: Held>(node: &P, count: &HandleAnchoring, writes: bool, anchoring: bool) {
    if !capture::capture(writes, || node.erased()) {
        return;
    }
    if count.internal.swap(true, Ordering::Relaxed) {
        return;
    }
    let erased: NodeRef = node.erased();
    node.header().lifetime.captured.fetch_add(1, Ordering::SeqCst);
    let lease: SharedLease = capture::lease();
    lease.take(erased.clone(), anchoring);
    let _ = count.lease.set(lease);
    if anchoring {
        capture::moved(erased);
    }
}

/// Releases a handle; dropping the last anchoring handle may settle its node (spec §10.1), and the
/// last captured one may leave a memo unread (spec §12).
pub(crate) fn count_dropped_handle<P: Held>(node: &P, count: &HandleAnchoring, anchoring: bool) {
    let header: &Header = node.header();
    if count.internal.load(Ordering::Relaxed) {
        let ended: bool = count.lease.get().is_some_and(|lease: &SharedLease| !lease.release(header.id));
        if !ended {
            let before: usize = header.lifetime.captured.fetch_sub(1, Ordering::SeqCst);
            debug_assert!(before > 0, "lithia: a captured handle dropped a count it did not hold");
            if before == 1 {
                support::counts::check_unread(&*node.erased());
            }
            return;
        }
    }
    let last: bool = anchoring && {
        let before: usize = header.lifetime.anchors.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before & !support::RISING > 0, "lithia: a handle dropped an anchor it did not hold");
        before & !support::RISING == 1
    };
    if last {
        support::counts::note_last_anchor_fell(node.erased());
    }
}

/// The handles one `move` body took over, by node. A one-shot block ends its lease when it is
/// dropped: the handles it moved out and that live on count as outside handles from then on.
pub(crate) struct Lease(Mutex<LeaseState>);

struct LeaseState {
    ended: bool,
    /// Live handles per node, and whether they anchor.
    held: Vec<(NodeRef, bool, usize)>,
}

impl Lease {
    /// A lease no handle is under yet.
    pub(crate) fn new() -> SharedLease {
        Arc::new(Lease(Mutex::new(LeaseState { ended: false, held: Vec::new() })))
    }

    /// Counts one more handle of `node` under the lease.
    pub(crate) fn take(&self, node: NodeRef, anchoring: bool) {
        let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
        let id: NodeId = node.header().id;
        match guard.held.iter_mut().find(|(held, _, _): &&mut (NodeRef, bool, usize)| held.header().id == id) {
            Some((_, _, count)) => *count += 1,
            None => guard.held.push((node, anchoring, 1)),
        }
    }

    /// A leased handle of `node` drops: false once the lease has ended, when it counts as an outside handle.
    pub(crate) fn release(&self, node: NodeId) -> bool {
        let mut gone: Option<(NodeRef, bool, usize)> = None;
        let running: bool = {
            let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
            if !guard.ended
                && let Some(at) =
                    guard.held.iter().position(|(held, _, _): &(NodeRef, bool, usize)| held.header().id == node)
            {
                guard.held[at].2 -= 1;
                if guard.held[at].2 == 0 {
                    gone = Some(guard.held.swap_remove(at));
                }
            }
            !guard.ended
        };
        drop(gone);
        running
    }

    /// Ends the lease: each handle still alive starts counting as an outside handle.
    pub(crate) fn end(&self) {
        let _op: Operation = op::enter();
        let held: Vec<(NodeRef, bool, usize)> = {
            let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
            // Counted before the lease ends, so a leased handle another thread drops as an outside
            // handle afterwards takes off an anchor that is there.
            for (node, anchoring, count) in &guard.held {
                if *anchoring {
                    support::rise::add_lease_anchors(node.header(), *count, || node.clone());
                }
            }
            guard.ended = true;
            std::mem::take(&mut guard.held)
        };
        for (node, _, count) in held {
            let header: &Header = node.header();
            let before: usize = header.lifetime.captured.fetch_sub(count, Ordering::SeqCst);
            debug_assert!(before >= count, "lithia: a lease uncounted {count} of {before} captures");
            if before == count {
                support::counts::check_unread(&*node);
            }
        }
    }
}
