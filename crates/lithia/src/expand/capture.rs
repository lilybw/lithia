// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Capture mode: handle clones a `node!` expansion makes for a body are internal handles,
//! and the nodes they may write are recorded for the writer edges of the node being created.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::NodeRef;
use crate::engine::sync::{Mutex, MutexGuard};

/// A lease shared by the handles one `move` block took over.
pub(crate) type SharedLease = Arc<Lease>;
/// The nodes captures that may write recorded.
type Recorded = Vec<NodeRef>;

/// The capture mode of this thread's `node!` expansion, if one is under way: what it recorded, whether its captures
/// are read-only, the anchoring handles its `move` body took over and their lease; one lookup reaches all of it.
struct CaptureState {
    recording: RefCell<Option<Recorded>>,
    read_only: Cell<bool>,
    moved: RefCell<Vec<NodeRef>>,
    lease: RefCell<Option<SharedLease>>,
}

crate::engine::sync::thread_local! {
    static CAPTURE: CaptureState = const {
        CaptureState {
            recording: RefCell::new(None),
            read_only: Cell::new(false),
            moved: RefCell::new(Vec::new()),
            lease: RefCell::new(None),
        }
    };
}

/// Sets whether captures are read-only; returns what it was.
fn set_read_only(read_only: bool) -> bool {
    CAPTURE.try_with(|state: &CaptureState| state.read_only.replace(read_only)).unwrap_or(false)
}

/// Takes the handles a `move` body took over and their lease, ending this expansion's capture state.
fn take_moved() -> (Vec<NodeRef>, Option<SharedLease>) {
    CAPTURE
        .try_with(|state: &CaptureState| {
            (std::mem::take(&mut *state.moved.borrow_mut()), state.lease.borrow_mut().take())
        })
        .unwrap_or_default()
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
        let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();
        let held: Vec<(NodeRef, bool, usize)> = {
            let mut guard: MutexGuard<'_, LeaseState> = self.0.lock();
            // Counted before the lease ends, so a leased handle another thread drops as an outside
            // handle afterwards takes off an anchor that is there.
            for (node, anchoring, count) in &guard.held {
                if *anchoring {
                    crate::engine::lifetime::support::add_lease_anchors(node.header(), *count, || node.clone());
                }
            }
            guard.ended = true;
            std::mem::take(&mut guard.held)
        };
        for (node, _, count) in held {
            let header: &crate::engine::graph::node::Header = node.header();
            let before: usize = header.lifetime.captured.fetch_sub(count, Ordering::SeqCst);
            debug_assert!(before >= count, "lithia: a lease uncounted {count} of {before} captures");
            if before == count {
                crate::engine::lifetime::support::check_unread(header);
            }
        }
    }
}

/// The lease of the expansion under way on this thread.
pub(crate) fn lease() -> SharedLease {
    let fresh = || -> SharedLease { Arc::new(Lease(Mutex::new(LeaseState { ended: false, held: Vec::new() }))) };
    CAPTURE
        .try_with(|state: &CaptureState| state.lease.borrow_mut().get_or_insert_with(fresh).clone())
        .unwrap_or_else(|_| fresh())
}

/// Records an anchoring handle a `move` body took over: its count drops once the new node's
/// edges exist, when the expansion's `Captured` is dropped.
pub(crate) fn moved(node: NodeRef) {
    let _ = CAPTURE.try_with(|state: &CaptureState| state.moved.borrow_mut().push(node));
}

/// Whether handle clones on this thread are captures right now.
pub(crate) fn active() -> bool {
    CAPTURE.try_with(|state: &CaptureState| state.recording.borrow().is_some()).unwrap_or(false)
}

/// Records a captured node; `writes` is false for read-only captures and `Accessor`s, which are not recorded.
pub(crate) fn record(node: NodeRef, writes: bool) {
    let _ = capture(writes, || node);
}

/// Whether handle clones on this thread are captures right now; records the node `node` makes if this one may write,
/// as only writer edges read the record (spec §7.4).
pub(crate) fn capture(writes: bool, node: impl FnOnce() -> NodeRef) -> bool {
    CAPTURE
        .try_with(|state: &CaptureState| {
            let mut recording: std::cell::RefMut<'_, Option<Recorded>> = state.recording.borrow_mut();
            let Some(list) = recording.as_mut() else {
                return false;
            };
            if writes && !state.read_only.get() {
                list.push(node());
            }
            true
        })
        .unwrap_or(false)
}

/// Runs `f` with its handle clones recorded as read-only.
pub(crate) fn read_only<T>(f: impl FnOnce() -> T) -> T {
    let previous: bool = set_read_only(true);
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            let _ = set_read_only(self.0);
        }
    }
    let _reset: Reset = Reset(previous);
    f()
}

/// The nodes an expansion captured, handed to node creation.
/// `let captured: Captured = session.finish();`
#[doc(hidden)]
#[derive(Default)]
pub struct Captured(pub(crate) Recorded, Vec<NodeRef>, pub(crate) Option<SharedLease>);

impl Drop for Captured {
    fn drop(&mut self) {
        // Handles moved into the body stop counting only now, after creation registered its edges.
        let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();
        for node in std::mem::take(&mut self.1) {
            let before: usize = node.header().lifetime.anchors.fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
                & !crate::engine::lifetime::support::RISING;
            debug_assert!(before > 0, "lithia: a moved handle dropped an anchor it did not hold");
            if before == 1 {
                crate::engine::lifetime::support::raise_fallen(node);
            }
        }
    }
}

/// Marks captures read-only while it lives on this thread; see `Capturing::read_only`.
#[doc(hidden)]
#[must_use = "captures are read-only only while the guard lives"]
pub struct ReadOnly(Option<bool>, PhantomData<*const ()>);

impl Drop for ReadOnly {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            let _ = set_read_only(previous);
        }
    }
}

/// One `node!` expansion's capture clones; ends capture mode when finished or dropped.
#[doc(hidden)]
pub struct Capturing {
    outer: Option<Recorded>,
    done: bool,
}

impl Capturing {
    /// Starts capture mode on this thread.
    pub fn begin() -> Capturing {
        let outer: Option<Recorded> =
            CAPTURE.try_with(|state: &CaptureState| state.recording.borrow_mut().replace(Vec::new())).ok().flatten();
        Capturing { outer, done: false }
    }

    /// While the guard lives and `read_only` holds, marks the nodes captures record as read-only.
    pub fn read_only(&self, read_only: bool) -> ReadOnly {
        ReadOnly(read_only.then(|| set_read_only(true)), PhantomData)
    }

    /// Ends capture mode and returns what was recorded.
    pub fn finish(mut self) -> Captured {
        self.done = true;
        let recorded: Recorded = self.restore();
        let (moved, lease): (Vec<NodeRef>, Option<SharedLease>) = take_moved();
        Captured(recorded, moved, lease)
    }

    fn restore(&mut self) -> Recorded {
        let outer: Option<Recorded> = self.outer.take();
        CAPTURE
            .try_with(|state: &CaptureState| std::mem::replace(&mut *state.recording.borrow_mut(), outer))
            .ok()
            .flatten()
            .unwrap_or_default()
    }
}

impl Drop for Capturing {
    fn drop(&mut self) {
        if !self.done {
            drop(self.restore());
            let (moved, lease): (Vec<NodeRef>, Option<SharedLease>) = take_moved();
            drop(Captured(Vec::new(), moved, lease));
        }
    }
}
