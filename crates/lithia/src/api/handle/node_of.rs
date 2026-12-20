// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A handle's reserved sub-node `node`: the node it stands for, with everything about the node itself, its
//! state, error, site, identity and own value (spec §3.3, §3.4, §3.7).

use std::fmt;

use crate::api::handle::readers::{ErrorReader, StateReader};
use crate::api::handle::{Accessor, DerivedNode, Readable, SourceNode, Writable};
use crate::api::sub_graph::SubGraphType;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::place::Place;
use crate::engine::lifetime::handles::HandleCount;
use crate::expand::keyed::HandleId;
use crate::{Changes, Ghosted, NodeValue, Ref, Rejected, Site};

/// The node a handle of type `T` stands for, its reserved sub-node `node`: a host-node's for a sub-graph.
/// `let count: SourceNode<u32> = node!(3); assert_eq!(count.node.state().get(), State::Ready);`
pub struct NodeOf<T: HasNode> {
    pub(crate) inner: T::Inner,
}

/// What a handle's `node` holds: a node's handle its own place and count, any other its host-node's handle.
#[doc(hidden)]
pub trait HasNode {
    /// What `NodeOf<Self>` holds.
    type Inner;
}

/// A node's handle's own state: where the value lives, and how the handle counts (spec §4.2, §10.1).
#[doc(hidden)]
pub struct Leaf<K: NodeValue> {
    pub(crate) place: Place<K>,
    pub(crate) internal: HandleCount,
}

impl<K: NodeValue> Leaf<K> {
    pub(crate) fn new(place: Place<K>, internal: HandleCount) -> Leaf<K> {
        Leaf { place, internal }
    }
}

/// A host-node's handle whose node a sub-graph's `node` scopes: a `SourceNode` or a `DerivedNode` (spec §10.2).
#[doc(hidden)]
pub trait ScopeByHandles {
    /// Marks the node to live by its handles alone.
    fn __lithia_scope(&self);
}

/// A host-node's handle whose value a sub-graph's `node` updates in place: a `SourceNode` (spec §3.3).
#[doc(hidden)]
pub trait Update: Writable {
    /// Replaces the value with `f` of the current one, or returns `Err(Ghosted)`.
    fn __lithia_try_update(&self, f: impl FnOnce(&Self::Value) -> Self::Value) -> Result<(), Ghosted>;
    /// Panics as a write to a ghost does.
    fn __lithia_ghost_write(&self) -> !;
}

impl<K: NodeValue> ScopeByHandles for SourceNode<K> {
    fn __lithia_scope(&self) {
        crate::engine::lifetime::support::edges::scope(&self.place().erased());
    }
}

impl<K: NodeValue> ScopeByHandles for DerivedNode<K> {
    fn __lithia_scope(&self) {
        crate::engine::lifetime::support::edges::scope(&self.place().erased());
    }
}

impl<K: NodeValue> Update for SourceNode<K> {
    #[track_caller]
    fn __lithia_try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        self.place().write(true, f)
    }

    #[track_caller]
    fn __lithia_ghost_write(&self) -> ! {
        self.place().ghost_write_panic()
    }
}

impl<T: HasNode> NodeOf<T> {
    /// The `node` of a handle that holds `inner`; only lithia's expansions build one.
    #[doc(hidden)]
    pub fn __lithia_new(inner: T::Inner) -> NodeOf<T> {
        NodeOf { inner }
    }

    /// What it holds: the host-node's handle, for a sub-graph or a named type.
    #[doc(hidden)]
    pub fn __lithia_inner(&self) -> &T::Inner {
        &self.inner
    }
}

// What the crate's own tests reach of a handle's node.
#[cfg(test)]
impl<K: NodeValue, T: HasNode<Inner = Leaf<K>>> NodeOf<T> {
    /// The header of the node that schedules it: the node, or an output's host-node.
    pub(crate) fn header(&self) -> &crate::engine::graph::header::Header {
        self.inner.place.header()
    }

    /// That node, type-erased.
    pub(crate) fn erased(&self) -> crate::engine::graph::node::NodeRef {
        self.inner.place.erased()
    }

    /// The node itself, for a handle to a node's own value.
    pub(crate) fn typed(&self) -> Option<&crate::engine::graph::node::TypedNodeRef<K>> {
        self.inner.place.typed()
    }
}

/// A copy of `old` changed by `f`, the value `modify` publishes.
fn modified<K: Clone>(old: &K, f: impl FnOnce(&mut K)) -> K {
    let mut copy: K = old.clone();
    f(&mut copy);
    copy
}

// A node's own handle's `node` is the node itself, which the handle's own methods also reach (spec §3.3).
macro_rules! leaf_reads {
    ($($ty:ident),+) => {$(
        impl<K: NodeValue> NodeOf<$ty<K>> {
            /// The node's state, as a reader that reruns a child only when it changes; an output's is its host-node's.
            /// `node!(|count.node.state() as state| *state.get() == State::Pending)`
            #[must_use = "a reader dropped at once anchors and lets go of the node for nothing"]
            pub fn state(&self) -> StateReader {
                StateReader::of(&self.inner.place.handle())
            }

            /// The node's error, its latest failure until its next success, as a reader as `state()` gives.
            /// `if let Some(failure) = &*count.node.error().get() { eprintln!("{failure}"); }`
            #[must_use = "a reader dropped at once anchors and lets go of the node for nothing"]
            pub fn error(&self) -> ErrorReader {
                ErrorReader::of(&self.inner.place.handle())
            }

            /// Where the node was created, with its name and node path; an output's is its host-node's (spec §4.3).
            /// `eprintln!("made at {}", count.node.site());`
            pub fn site(&self) -> &'static Site {
                self.inner.place.header().site
            }

            /// The node's identity, as its handle's `id()` gives it; an output has its own (spec §5.1).
            /// `assert_eq!(count.node.id(), count.id());`
            pub fn id(&self) -> NodeId {
                self.inner.place.id()
            }

            /// The node's current value. Panics if it is a ghost under `disposed: FAIL`.
            #[track_caller]
            pub fn get(&self) -> Ref<K> {
                self.inner.place.read_or_panic()
            }

            /// The node's current value, or `Err(Ghosted)` where `get` would panic.
            #[must_use = "a read has no effect; use the value or drop the call"]
            pub fn try_get(&self) -> Result<Ref<K>, Ghosted> {
                self.inner.place.read()
            }

            /// Calls `f` with the current value, borrowed; `f` may not write nodes. Panics like `get`.
            /// `let label: String = name.node.with(|name: &String| name.to_uppercase());`
            #[track_caller]
            pub fn with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
                self.inner.place.read_with(f)
            }

            /// Stream of the node's values from now on: the current value first, then each change.
            #[must_use = "a stream does nothing unless polled"]
            pub fn changes(&self) -> Changes<K> {
                self.inner.place.changes()
            }
        }
    )+};
}

leaf_reads!(SourceNode, DerivedNode, Accessor);

impl<K: NodeValue> NodeOf<SourceNode<K>> {
    /// Replaces the node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: K) {
        if self.inner.place.write(false, move |_: &K| value).is_err() {
            self.inner.place.ghost_write_panic();
        }
    }

    /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
    #[track_caller]
    pub fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        // A write fails before it computes the new value, so a rejected value is still here.
        let mut held: Option<K> = Some(value);
        let written: Result<(), Ghosted> =
            self.inner.place.write(false, |_: &K| -> K { held.take().expect("a write computes its value once") });
        written.map_err(|_: Ghosted| Rejected(held.take().expect("a rejected write keeps its value")))
    }

    /// Replaces the node's value with `f(&old)` under its write lock. Panics on a ghost.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&K) -> K) {
        if self.try_update(f).is_err() {
            self.inner.place.ghost_write_panic();
        }
    }

    /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        self.inner.place.write(true, f)
    }

    /// Mutates a copy of the node's value in place and publishes it. Panics on a ghost.
    /// `history.node.modify(|v: &mut Vec<u32>| v.push(1));`
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut K))
    where
        K: Clone,
    {
        self.update(move |old: &K| modified(old, f));
    }

    /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), Ghosted>
    where
        K: Clone,
    {
        self.try_update(move |old: &K| modified(old, f))
    }

    /// Lets the node live by its handles alone, for every holder and for good, as the handle's `scoped` does.
    pub fn scoped(&self) {
        crate::engine::lifetime::support::edges::scope(&self.inner.place.erased());
    }
}

impl<K: NodeValue> NodeOf<DerivedNode<K>> {
    /// Lets the node live by its handles alone, for every holder and for good, as the handle's `scoped` does.
    pub fn scoped(&self) {
        crate::engine::lifetime::support::edges::scope(&self.inner.place.erased());
    }
}

// A sub-graph's or a named type's `node` is its host-node, which reads and writes as its handle does; the
// sub-graph keeps its own methods for its sub-nodes (spec §3.7).
impl<T: HasNode> NodeOf<T>
where
    T::Inner: Readable,
{
    /// The host-node's state, as a reader that reruns a child only when it changes (spec §3.4).
    /// `node!(|rect.node.state() as state| *state.get() == State::Ready)`
    #[must_use = "a reader dropped at once anchors and lets go of the node for nothing"]
    pub fn state(&self) -> StateReader {
        StateReader::of(&Readable::__lithia_node(&self.inner))
    }

    /// The host-node's error, its latest failure until its next success, as a reader (spec §3.4).
    #[must_use = "a reader dropped at once anchors and lets go of the node for nothing"]
    pub fn error(&self) -> ErrorReader {
        ErrorReader::of(&Readable::__lithia_node(&self.inner))
    }

    /// Where the host-node was created, with the sub-graph's name and node path (spec §4.3).
    /// `assert_eq!(pos.node.site().path, <Pos as SubGraphType>::PATH);`
    pub fn site(&self) -> &'static Site {
        Readable::__lithia_node(&self.inner).0.header().site
    }

    /// The host-node's current value. Panics if it is a ghost under `disposed: FAIL`.
    #[track_caller]
    pub fn get(&self) -> Ref<<T::Inner as Readable>::Value> {
        Readable::get(&self.inner)
    }

    /// The host-node's current value, or `Err(Ghosted)` where `get` would panic.
    #[must_use = "a read has no effect; use the value or drop the call"]
    pub fn try_get(&self) -> Result<Ref<<T::Inner as Readable>::Value>, Ghosted> {
        Readable::try_get(&self.inner)
    }

    /// Calls `f` with the host-node's value, borrowed; `f` may not write nodes. Panics like `get`.
    /// `let label: String = person.node.with(|name: &String| name.to_uppercase());`
    #[track_caller]
    pub fn with<R>(&self, f: impl FnOnce(&<T::Inner as Readable>::Value) -> R) -> R {
        Readable::with(&self.inner, f)
    }

    /// Stream of the host-node's own values from now on.
    #[must_use = "a stream does nothing unless polled"]
    pub fn changes(&self) -> Changes<<T::Inner as Readable>::Value> {
        Readable::changes(&self.inner)
    }
}

impl<T: HasNode> NodeOf<T>
where
    T::Inner: Writable,
{
    /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: <T::Inner as Writable>::Value) {
        Writable::set(&self.inner, value);
    }

    /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
    #[track_caller]
    pub fn try_set(&self, value: <T::Inner as Writable>::Value) -> Result<(), Rejected<<T::Inner as Writable>::Value>> {
        Writable::try_set(&self.inner, value)
    }
}

impl<T: HasNode> NodeOf<T>
where
    T::Inner: HandleId,
{
    /// The host-node's identity, as its handle's `id()` gives it (spec §5.1).
    /// `assert_eq!(rect.node.id(), rect.node.handle().id());`
    pub fn id(&self) -> NodeId {
        self.inner.__lithia_node_id()
    }

    /// The host-node's handle, which this node holds: a `DerivedNode<T>` for a derived host-node (spec §3.7).
    /// `let host: DerivedNode<u32> = split.node.handle().clone();`
    pub fn handle(&self) -> &T::Inner {
        &self.inner
    }
}

impl<T: HasNode> NodeOf<T>
where
    T::Inner: Update,
{
    /// Replaces the host-node's value with `f` of the current one. Panics on a ghost.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&<T::Inner as Writable>::Value) -> <T::Inner as Writable>::Value) {
        if self.inner.__lithia_try_update(f).is_err() {
            self.inner.__lithia_ghost_write();
        }
    }

    /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_update(
        &self,
        f: impl FnOnce(&<T::Inner as Writable>::Value) -> <T::Inner as Writable>::Value,
    ) -> Result<(), Ghosted> {
        self.inner.__lithia_try_update(f)
    }

    /// Mutates a copy of the host-node's value in place and publishes it. Panics on a ghost.
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut <T::Inner as Writable>::Value))
    where
        <T::Inner as Writable>::Value: Clone,
    {
        self.update(move |old: &<T::Inner as Writable>::Value| modified(old, f));
    }

    /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut <T::Inner as Writable>::Value)) -> Result<(), Ghosted>
    where
        <T::Inner as Writable>::Value: Clone,
    {
        self.try_update(move |old: &<T::Inner as Writable>::Value| modified(old, f))
    }
}

impl<T: HasNode> NodeOf<T>
where
    T::Inner: ScopeByHandles,
{
    /// Lets the host-node live by its handles alone, its sub-nodes' included, for every holder and for good
    /// (spec §10.2). `let rect = node!(w: 2u32, h: 3u32); rect.node.scoped();`
    pub fn scoped(&self) {
        self.inner.__lithia_scope();
    }
}

/// A sub-graph's subtles, which its struct's `SubGraphType` names (spec §4.3).
impl<T: HasNode + SubGraphType> NodeOf<T> {
    /// The names of the sub-graph's subtles, its sub-nodes, in the order they are declared: `SubGraphType::SUBTLE_NAMES`.
    /// `assert_eq!(node!(w: 2u32, h: 3u32).node.subtle_names(), ["w", "h"]);`
    pub fn subtle_names(&self) -> &'static [&'static str] {
        T::SUBTLE_NAMES
    }
}

impl<K: NodeValue> fmt::Debug for Leaf<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        crate::api::handle::debug_node(f, "NodeOf", &self.place)
    }
}

/// Formats as the handle it holds does: by the node's id, creator, state and site, never its value.
impl<T: HasNode> fmt::Debug for NodeOf<T>
where
    T::Inner: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.inner, f)
    }
}
