// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How handles count towards their node's life: outside handles anchor it, captures count apart, and the handles a
//! `move` block took over count under its lease until it ends (spec §4.2, §10.1).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::NodeValue;
use crate::api::handle::{HandlePart, NodeHandle};
use crate::engine::graph::lifetime::OutputLifetime;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::AnyOutput;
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
    count: std::sync::atomic::AtomicBool,
    lease: std::sync::OnceLock<SharedLease>,
}

impl HandleAnchoring {
    #[allow(clippy::disallowed_types)]
    pub(crate) fn new(internal: bool) -> HandleAnchoring {
        HandleAnchoring { count: std::sync::atomic::AtomicBool::new(internal), lease: std::sync::OnceLock::new() }
    }
}

/// What a handle holds of its node: a place, or for a node's state or error, the node and an output's index.
pub(crate) trait Held {
    /// The node that schedules it.
    fn as_node(&self) -> &dyn AnyNode;
    /// The node and the output's index, type-erased.
    fn handle(&self) -> NodeHandle;
    /// The output's own count, for an output.
    fn output(&self) -> Option<&OutputLifetime>;
}

impl<K: NodeValue> Held for ValueLocation<K> {
    fn as_node(&self) -> &dyn AnyNode {
        ValueLocation::as_node(self)
    }

    fn handle(&self) -> NodeHandle {
        ValueLocation::handle(self)
    }

    fn output(&self) -> Option<&OutputLifetime> {
        match self {
            ValueLocation::Node(_) => None,
            ValueLocation::Output(_, cell) => Some(cell.lifetime()),
        }
    }
}

impl Held for NodeHandle {
    fn as_node(&self) -> &dyn AnyNode {
        self.node.as_node()
    }

    fn handle(&self) -> NodeHandle {
        self.clone()
    }

    fn output(&self) -> Option<&OutputLifetime> {
        self.output_index.map(|index: u32| self.node.outputs()[index as usize].lifetime())
    }
}

/// A node or an output held as by an outside handle, where no handle may be there yet, or any more.
pub(crate) struct HeldAsByAHandle(NodeHandle);

impl HeldAsByAHandle {
    /// Holds `node`, or its output at `output_index`. Not while the batch is borrowed: a node reached again may owe a run.
    pub(crate) fn new(node: NodeRef, output_index: Option<u32>) -> HeldAsByAHandle {
        let handle: NodeHandle = NodeHandle { node, output_index, part: HandlePart::Value };
        add_outside(&handle, 1);
        HeldAsByAHandle(handle)
    }

    /// The node, or the host-node of the output.
    pub(crate) fn node(&self) -> &NodeRef {
        &self.0.node
    }
}

impl Drop for HeldAsByAHandle {
    fn drop(&mut self) {
        drop_outside(&self.0);
    }
}

/// Counts `count` more outside handles of `held`, which anchor its node, and for an output, hold what depends on it.
pub(crate) fn add_outside<P: Held>(held: &P, count: usize) {
    support::rise::add_anchors(held.as_node().lifetime(), count, || held.handle().node);
    if let Some(output) = held.output() {
        output.anchors.fetch_add(count, Ordering::SeqCst);
        settle_own_count(held, output);
    }
}

/// Takes back one outside handle of `held`; the last may let go of its node (spec §10.1), or of what depends on a
/// scoped output (spec §10.2).
pub(crate) fn drop_outside<P: Held>(held: &P) {
    if let Some(output) = held.output() {
        let before: usize = output.anchors.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "lithia: an output's handle dropped a count it did not hold");
        if before == 1 {
            settle_own_count(held, output);
        }
    }
    support::counts::drop_anchor(held.as_node().lifetime(), || held.handle().node);
}

/// An outside handle of `held`, an `output`, came, or its last one went: if it is scoped or its host-node disposed, what
/// depends on it goes on or stops.
fn settle_own_count<P: Held>(held: &P, output: &OutputLifetime) {
    crate::engine::sync::seq_cst_handshake();
    if (output.scoped.load(Ordering::SeqCst) || held.as_node().visible_state().is_ghost())
        && let NodeHandle { node, output_index: Some(index), .. } = held.handle()
    {
        support::edges::settle_output(&node, index);
    }
}

/// Records a new handle: internal in capture mode, otherwise an outside handle.
pub(crate) fn count_new_handle<P: Held>(node: &P, writes: bool) -> bool {
    if capture::capture(writes, || node.handle().node) {
        node.as_node().lifetime().captured.fetch_add(1, Ordering::SeqCst);
        return true;
    }
    anchor_outside(node, writes)
}

/// Counts an outside handle, which anchors its node unless it only reads a plain source node; returns false.
pub(crate) fn anchor_outside<P: Held>(node: &P, writes: bool) -> bool {
    // `writes` is false only for `Accessor` and a state or error reader, which anchor only a node with a body.
    if writes || node.as_node().has_body() {
        add_outside(node, 1);
    }
    false
}

/// Records a node a body reaches by a field path, without a handle of its own.
pub(crate) fn record_field<P: Held>(node: &P, writes: bool) {
    let _ = capture::capture(writes, || node.handle().node);
}

/// Flags a handle a `move` body takes as internal, under the expansion's lease; its anchoring
/// count drops after creation.
pub(crate) fn take_moved<P: Held>(node: &P, count: &HandleAnchoring, writes: bool, anchoring: bool) {
    if !capture::capture(writes, || node.handle().node) {
        return;
    }
    if count.count.swap(true, Ordering::Relaxed) {
        return;
    }
    let handle: NodeHandle = node.handle();
    node.as_node().lifetime().captured.fetch_add(1, Ordering::SeqCst);
    let lease: SharedLease = capture::lease();
    lease.take(handle.clone(), anchoring);
    let _ = count.lease.set(lease);
    if anchoring {
        capture::moved(handle);
    }
}

/// Releases a handle; dropping the last anchoring handle may settle its node (spec §10.1), and the
/// last captured one may leave a memo unread (spec §12).
pub(crate) fn count_dropped_handle<P: Held>(node: &P, count: &HandleAnchoring, anchoring: bool) {
    if count.count.load(Ordering::Relaxed) {
        let ended: bool = count.lease.get().is_some_and(|lease: &SharedLease| !lease.release(&node.handle()));
        if !ended {
            let before: usize = node.as_node().lifetime().captured.fetch_sub(1, Ordering::SeqCst);
            debug_assert!(before > 0, "lithia: a captured handle dropped a count it did not hold");
            if before == 1 {
                support::counts::check_unread(node.as_node());
            }
            return;
        }
    }
    if anchoring {
        drop_outside(node);
    }
}

/// The handles one `move` body took over, by node and output. A one-shot block ends its lease when it is
/// dropped: the handles it moved out and that live on count as outside handles from then on.
pub(crate) struct Lease(Mutex<LeaseState>);

struct LeaseState {
    ended: bool,
    held: Vec<LeasedHandles>,
}

/// The live handles of one node, or of one output, under a lease.
struct LeasedHandles {
    handle: NodeHandle,
    anchoring: bool,
    count: usize,
}

impl LeasedHandles {
    fn is_of(&self, handle: &NodeHandle) -> bool {
        self.handle.node.identity().id == handle.node.identity().id && self.handle.output_index == handle.output_index
    }
}

impl Lease {
    /// A lease no handle is under yet.
    pub(crate) fn new() -> SharedLease {
        Arc::new(Lease(Mutex::new(LeaseState { ended: false, held: Vec::new() })))
    }

    /// Counts one more handle as `handle` under the lease.
    pub(crate) fn take(&self, handle: NodeHandle, anchoring: bool) {
        let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
        match guard.held.iter_mut().find(|held: &&mut LeasedHandles| held.is_of(&handle)) {
            Some(held) => held.count += 1,
            None => guard.held.push(LeasedHandles { handle, anchoring, count: 1 }),
        }
    }

    /// A leased handle as `handle` drops: false once the lease has ended, when it counts as an outside handle.
    pub(crate) fn release(&self, handle: &NodeHandle) -> bool {
        let mut gone: Option<LeasedHandles> = None;
        let running: bool = {
            let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
            if !guard.ended
                && let Some(at) = guard.held.iter().position(|held: &LeasedHandles| held.is_of(handle))
            {
                guard.held[at].count -= 1;
                if guard.held[at].count == 0 {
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
        let ended: Vec<LeasedHandles> = {
            let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
            // Counted before the lease ends, so a leased handle another thread drops as an outside
            // handle afterwards takes off an anchor that is there.
            for held in guard.held.iter().filter(|held: &&LeasedHandles| held.anchoring) {
                add_outside(&held.handle, held.count);
            }
            guard.ended = true;
            std::mem::take(&mut guard.held)
        };
        for LeasedHandles { handle: NodeHandle { node, .. }, count, .. } in ended {
            let before: usize = node.lifetime().captured.fetch_sub(count, Ordering::SeqCst);
            debug_assert!(before >= count, "lithia: a lease uncounted {count} of {before} captures");
            if before == count {
                support::counts::check_unread(&*node);
            }
        }
    }
}
