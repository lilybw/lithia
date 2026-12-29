// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Capture mode: handle clones a `node!` expansion makes for a body are internal handles,
//! and the nodes they may write are recorded for the writer edges of the node being created.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;

use crate::api::handle::NodeHandle;
use crate::engine::graph::node::NodeRef;
use crate::engine::lifetime::handles::{Lease, SharedLease, drop_outside};

/// The nodes captures that may write recorded.
type Recorded = Vec<NodeRef>;

/// The capture mode of this thread's `node!` expansion, if one is under way: what it recorded, whether its captures
/// are read-only, the anchoring handles its `move` body took over and their lease; one lookup reaches all of it.
struct CaptureState {
    recording: RefCell<Option<Recorded>>,
    read_only: Cell<bool>,
    moved: RefCell<Vec<NodeHandle>>,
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
fn take_moved() -> (Vec<NodeHandle>, Option<SharedLease>) {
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
pub(crate) fn moved(handle: NodeHandle) {
    let _ = CAPTURE.try_with(|state: &CaptureState| state.moved.borrow_mut().push(handle));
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
pub struct Captured {
    /// The nodes the body may write.
    pub(crate) write_targets: Recorded,
    /// The handles that moved into the body, each an outside one until creation has its edges.
    moved: Vec<NodeHandle>,
    pub(crate) lease: Option<SharedLease>,
}

impl Captured {
    /// Adds what `other` captured, whose lease stays with the block that ends it.
    pub(super) fn join(&mut self, mut other: Captured) {
        self.write_targets.append(&mut other.write_targets);
        self.moved.append(&mut other.moved);
    }
}

impl Drop for Captured {
    fn drop(&mut self) {
        // Handles moved into the body stop counting only now, after creation registered its edges.
        let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();
        for handle in std::mem::take(&mut self.moved) {
            drop_outside(&handle);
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
        let (moved, lease): (Vec<NodeHandle>, Option<SharedLease>) = take_moved();
        Captured { write_targets: recorded, moved, lease }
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
            let (moved, lease): (Vec<NodeHandle>, Option<SharedLease>) = take_moved();
            drop(Captured { write_targets: Vec::new(), moved, lease });
        }
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::fixtures::source;

    #[test]
    fn captures_record_the_nodes_that_may_write_and_end_when_finished_or_dropped() {
        let node: NodeRef = source().node.erased();
        assert!(!active(), "no capture yet");
        let outer: Capturing = Capturing::begin();
        assert!(active());
        record(node.clone(), true);
        record(node.clone(), false);
        {
            let _guard: ReadOnly = outer.read_only(true);
            record(node.clone(), true);
        }
        record(node.clone(), true);
        // A capture inside another keeps its own record, and the outer one goes on after it, finished or not.
        let inner: Capturing = Capturing::begin();
        record(node.clone(), true);
        assert_eq!(inner.finish().write_targets.len(), 1);
        assert!(active(), "the outer capture goes on");
        drop(Capturing::begin());
        assert!(active(), "so it does after an abandoned one");
        let captured: Captured = outer.finish();
        assert_eq!(captured.write_targets.len(), 2, "the writes the outer capture saw, not the read-only one");
        assert!(!active());
        drop(Capturing::begin());
        assert!(!active(), "an abandoned capture ends");
    }

    /// The sub-nodes of a test sub-graph: one source node.
    #[derive(Clone)]
    struct Subs(crate::SourceHandle<u32>);

    impl crate::api::sub_graph::SubNodes for Subs {
        fn __lithia_move_dep(&self, read_only: bool) {
            crate::Readable::__lithia_move_dep(&self.0, read_only);
        }

        fn __lithia_each_node(&self, each: &mut dyn FnMut(crate::api::handle::NodeHandle)) {
            crate::Readable::__lithia_each_node(&self.0, each);
        }

        fn __lithia_field(&self) {
            crate::expand::sub_graph::field_of(&self.0);
        }
    }

    #[test]
    fn a_sub_graph_reached_by_a_field_path_or_moved_records_its_host_node_and_its_sub_nodes() {
        use crate::api::sub_graph::SubGraph;
        let graph: SubGraph<crate::SourceHandle<u32>, Subs> = SubGraph::from_parts(source(), Subs(source()));
        assert!(graph.__lithia_is_handle());
        // Outside a capture, nothing is recorded.
        graph.__lithia_field();
        let capturing: Capturing = Capturing::begin();
        graph.__lithia_field();
        assert_eq!(capturing.finish().write_targets.len(), 2, "the host-node and its sub-node, as nodes it may write");
        for read_only in [false, true] {
            let graph: SubGraph<crate::SourceHandle<u32>, Subs> = SubGraph::from_parts(source(), Subs(source()));
            let capturing: Capturing = Capturing::begin();
            if read_only {
                graph.__lithia_move_ro();
            } else {
                graph.__lithia_move();
            }
            let captured: Captured = capturing.finish();
            // The host-node's handle and the sub-node's are flagged internal, once each.
            assert_eq!(captured.moved.len(), 2, "read-only: {read_only}");
            drop(captured);
        }
        let graph: SubGraph<crate::SourceHandle<u32>, Subs> = SubGraph::from_parts(source(), Subs(source()));
        let capturing: Capturing = Capturing::begin();
        crate::Readable::__lithia_move_dep(&graph, false);
        assert_eq!(capturing.finish().moved.len(), 2);
    }
}
