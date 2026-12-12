// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!` returns for a host-node: its handle, with its sub-nodes as fields (spec §3.7).

use std::fmt;
use std::ops::Deref;

use crate::changes::Changes;
use crate::handles::{Accessor, DerivedNode, Dispose, NodeHandle, Readable, Reflow, Setter, SourceNode, Writable};
use crate::{Ghosted, NodeValue, Ref, Rejected};

/// A host-node's handle `N` and its sub-nodes `F`, a struct `node!` defines; reads, writes and dependencies go to `N`,
/// fields through `Deref`. `let rect = node!(w: 2u32, h: 3u32); rect.w.set(4); let w: &SourceNode<u32> = &rect.w;`
pub struct SubGraph<N, F> {
    host: N,
    subs: F,
}

/// The sub-nodes of a sub-graph, as `node!` declares them; hidden, implemented by its expansion.
#[doc(hidden)]
pub trait SubNodes: Clone + Send + Sync + 'static {
    /// Flags each sub-node's handle as one a `move` body takes over (spec §4.2).
    fn __lithia_move_dep(&self, read_only: bool);
    /// Records each sub-node as one a body reaching it by a field path may write.
    fn __lithia_field(&self);
}

/// Makes the sub-graph of `host` and its sub-nodes `subs`.
#[doc(hidden)]
pub fn sub_graph<N, F: SubNodes>(host: N, subs: F) -> SubGraph<N, F> {
    SubGraph { host, subs }
}

/// Records a sub-node a body reaches by a field path, as one it may write (spec §4.2).
#[doc(hidden)]
pub fn field_of<R: Readable>(sub: &R) {
    if crate::expand::capture::active() {
        crate::expand::capture::record(sub.__lithia_node().0, true);
    }
}

impl<N, F> SubGraph<N, F> {
    /// The host-node's handle.
    pub fn host(&self) -> &N {
        &self.host
    }

    /// The host-node's handle and the sub-nodes, apart.
    pub fn into_parts(self) -> (N, F) {
        (self.host, self.subs)
    }
}

impl<N, F> Deref for SubGraph<N, F> {
    type Target = F;

    fn deref(&self) -> &F {
        &self.subs
    }
}

impl<N: Clone, F: Clone> Clone for SubGraph<N, F> {
    fn clone(&self) -> Self {
        SubGraph { host: self.host.clone(), subs: self.subs.clone() }
    }
}

impl<N: fmt::Debug, F> fmt::Debug for SubGraph<N, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubGraph").field("host", &self.host).finish_non_exhaustive()
    }
}

/// Formats the host-node's value as its handle does; a node of fields, of value `()`, has none.
impl<N: fmt::Display, F> fmt::Display for SubGraph<N, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A sub-graph reads as its host-node (spec §3.3, §3.7).
        fmt::Display::fmt(&self.host, f)
    }
}

impl<N: Readable, F: SubNodes> crate::handles::sealed::Sealed for SubGraph<N, F> {}

impl<N: Readable, F: SubNodes> Readable for SubGraph<N, F> {
    type Value = N::Value;

    #[track_caller]
    fn get(&self) -> Ref<N::Value> {
        self.host.get()
    }

    fn try_get(&self) -> Result<Ref<N::Value>, Ghosted> {
        self.host.try_get()
    }

    fn changes(&self) -> Changes<N::Value> {
        self.host.changes()
    }

    fn __lithia_node(&self) -> NodeHandle {
        self.host.__lithia_node()
    }

    fn __lithia_move_dep(&self, read_only: bool) {
        self.host.__lithia_move_dep(read_only);
        self.subs.__lithia_move_dep(read_only);
    }
}

impl<N: Readable, F: SubNodes> SubGraph<N, F> {
    /// The host-node's current value. Panics if it is a ghost under `disposed = FAIL`.
    #[track_caller]
    pub fn get(&self) -> Ref<N::Value> {
        self.host.get()
    }

    /// The host-node's current value, or `Err(Ghosted)` where `get` would panic.
    #[must_use = "a read has no effect; use the value or drop the call"]
    pub fn try_get(&self) -> Result<Ref<N::Value>, Ghosted> {
        self.host.try_get()
    }

    /// Stream of the host-node's own values from now on.
    #[must_use = "a stream does nothing unless polled"]
    pub fn changes(&self) -> Changes<N::Value> {
        self.host.changes()
    }

    /// Clones the sub-graph for a body, recorded as a capture its body only reads.
    #[doc(hidden)]
    pub fn __lithia_capture_ro(&self) -> Self
    where
        N: Clone,
    {
        crate::expand::capture::read_only(|| self.clone())
    }

    /// Flags the handles a `move` body is about to take as internal.
    #[doc(hidden)]
    pub fn __lithia_move(&self) {
        Readable::__lithia_move_dep(self, false);
    }

    /// Like `__lithia_move`, recorded as a capture its body only reads.
    #[doc(hidden)]
    pub fn __lithia_move_ro(&self) {
        Readable::__lithia_move_dep(self, true);
    }

    /// A field path whose value is this sub-graph.
    #[doc(hidden)]
    pub fn __lithia_is_handle(&self) -> bool {
        true
    }

    /// Records the host-node and its sub-nodes as ones a body reaching them by a field path may write.
    #[doc(hidden)]
    pub fn __lithia_field(&self) {
        if crate::expand::capture::active() {
            crate::expand::capture::record(self.host.__lithia_node().0, true);
        }
        self.subs.__lithia_field();
    }
}

impl<K: NodeValue, F: SubNodes> Writable for SubGraph<SourceNode<K>, F> {
    type Value = K;

    #[track_caller]
    fn set(&self, value: K) {
        self.host.set(value);
    }

    #[track_caller]
    fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        self.host.try_set(value)
    }
}

impl<K: NodeValue, F: SubNodes> SubGraph<SourceNode<K>, F> {
    /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: K) {
        self.host.set(value);
    }

    /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
    #[track_caller]
    pub fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        self.host.try_set(value)
    }

    /// Replaces the host-node's value with `f` of the current one. Panics on a ghost.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&K) -> K) {
        self.host.update(f);
    }

    /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        self.host.try_update(f)
    }

    /// Mutates a copy of the host-node's value in place and publishes it. Panics on a ghost.
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut K))
    where
        K: Clone,
    {
        self.host.modify(f);
    }

    /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), Ghosted>
    where
        K: Clone,
    {
        self.host.try_modify(f)
    }

    /// Read-only view of the host-node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K> {
        self.host.accessor()
    }

    /// Write-only view of the host-node.
    #[must_use = "a setter dropped at once anchors and lets go of the node for nothing"]
    pub fn setter(&self) -> Setter<K> {
        self.host.setter()
    }

    /// Lets the host-node live by its handles alone, its sub-nodes' included (spec §10.2).
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        SubGraph { host: self.host.scoped(), subs: self.subs }
    }
}

impl<K: NodeValue, F: SubNodes> SubGraph<DerivedNode<K>, F> {
    /// Read-only view of the host-node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K> {
        self.host.accessor()
    }

    /// Lets the host-node live by its handles alone, its sub-nodes' included (spec §10.2).
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        SubGraph { host: self.host.scoped(), subs: self.subs }
    }
}

impl<N: Readable + Reflow, F: SubNodes> Reflow for SubGraph<N, F> {
    fn __lithia_reflow_node(&self) -> NodeHandle {
        self.host.__lithia_reflow_node()
    }
}

impl<N: Readable + Dispose, F: SubNodes> Dispose for SubGraph<N, F> {
    fn __lithia_dispose_node(&self) -> NodeHandle {
        self.host.__lithia_dispose_node()
    }
}

impl<N: crate::expand::keyed::HandleId, F> crate::expand::keyed::HandleId for SubGraph<N, F> {
    fn __lithia_node_id(&self) -> crate::graph::ids::NodeId {
        self.host.__lithia_node_id()
    }
}
