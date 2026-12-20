// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Capture mode: handle clones a `node!` expansion makes for a body are internal handles,
//! and the nodes they may write are recorded for the writer edges of the node being created.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;

use crate::engine::graph::node::NodeRef;
use crate::engine::lifetime::handles::{Lease, SharedLease};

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

/// The lease of the expansion under way on this thread.
pub(crate) fn lease() -> SharedLease {
    CAPTURE
        .try_with(|state: &CaptureState| state.lease.borrow_mut().get_or_insert_with(Lease::new).clone())
        .unwrap_or_else(|_| Lease::new())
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
                crate::engine::lifetime::support::counts::raise_fallen(node);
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
