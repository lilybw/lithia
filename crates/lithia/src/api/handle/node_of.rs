// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A handle's reserved sub-node `node`: the node it stands for, with everything about the node itself, its
//! state, error, site, identity and own value (spec §3.3, §3.4, §3.7).

use std::fmt;
use std::marker::PhantomData;

use crate::api::handle::readers::{ErrorReader, StateReader};
use crate::api::handle::{
    DerivedHandle, Dispose, HeldStamp, Identified, Metadata, NodeHandle, Readable, Reflow, SourceHandle, Writable,
    load_at, sealed, set_at, try_load_at, try_set_at,
};
use crate::api::sub_graph::SubGraphType;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::place::ValueLocation;
use crate::engine::lifetime::handles::{HandleAnchoring, take_moved};
use crate::{Changes, DisposedError, NodeValue, Ref, SetError, Site};

#[doc = include_str!("../../../docs/node_of.md")]
pub struct NodeOf<T: TraceableOrigin> {
    pub(crate) inner: T::Inner,
}

/// What a handle's `node` holds: a node's own handle its place and count, any other its host-node's handle.
#[doc(hidden)]
pub trait TraceableOrigin {
    /// What `NodeOf<Self>` holds.
    type Inner;
}

/// A node's own handle, whose `node` holds a `PlainNode`: a `SourceHandle`, a `DerivedHandle` or an `Accessor`.
#[doc(hidden)]
pub trait PlainHostHandle {
    /// The node's value type.
    type Value: NodeValue;
    /// Whether the handle writes, which a capture records (spec §4.2).
    const WRITES: bool;
}

/// What a node's own handle holds in its `node`: where the value lives, and how the handle counts (spec §4.2,
/// §10.1); its capabilities are its handle's, `H`.
#[doc(hidden)]
pub struct PlainNode<H: PlainHostHandle> {
    pub(crate) place: ValueLocation<H::Value>,
    pub(crate) count: HandleAnchoring,
    handle: PhantomData<fn() -> H>,
}

impl<H: PlainHostHandle> PlainNode<H> {
    pub(crate) fn new(place: ValueLocation<H::Value>, count: HandleAnchoring) -> PlainNode<H> {
        PlainNode { place, count, handle: PhantomData }
    }

    /// Whether a handle of this kind anchors the node at `place`: all but an `Accessor` to a plain source node.
    pub(crate) fn anchoring(place: &ValueLocation<H::Value>) -> bool {
        H::WRITES || place.as_node().has_body()
    }
}

/// A host-node's handle whose node a `node` scopes: a `SourceHandle` or a `DerivedHandle` (spec §10.2).
#[doc(hidden)]
pub trait Scopable {
    /// Marks the node to live by its handles alone.
    fn __lithia_scope(&self);
}

/// A host-node's handle whose value a `node` updates in place: a `SourceHandle` (spec §3.3).
#[doc(hidden)]
pub trait InPlaceMutable: Writable {
    /// Replaces the value with `f` of the current one, or returns `Err(DisposedError)`.
    fn __lithia_try_update(&self, f: impl FnOnce(&Self::Value) -> Self::Value) -> Result<(), DisposedError>;
    /// Panics as a write to a ghost does, if the node is one.
    fn __lithia_panic_if_ghost(&self);
}

impl<H: PlainHostHandle> sealed::Sealed for PlainNode<H> {}

// A node's own `node` reads as its handle does, and is what the handle's own methods read (spec §3.3).
impl<H: PlainHostHandle> Readable for PlainNode<H> {
    type Value = H::Value;

    #[track_caller]
    fn get(&self) -> Ref<H::Value> {
        self.place.read_or_panic()
    }

    fn try_get(&self) -> Result<Ref<H::Value>, DisposedError> {
        self.place.read()
    }

    fn changes(&self) -> Changes<H::Value> {
        self.place.changes()
    }

    #[track_caller]
    fn with<R>(&self, f: impl FnOnce(&H::Value) -> R) -> R {
        self.place.read_with(f)
    }

    fn __lithia_node(&self) -> NodeHandle {
        self.place.handle()
    }

    fn __lithia_move_dep(&self, read_only: bool) {
        let anchoring: bool = PlainNode::<H>::anchoring(&self.place);
        if read_only {
            crate::expand::capture::read_only(|| take_moved(&self.place, &self.count, H::WRITES, anchoring))
        } else {
            take_moved(&self.place, &self.count, H::WRITES, anchoring)
        }
    }

    fn __lithia_site(&self) -> &'static Site {
        self.place.site()
    }
}

impl<H: PlainHostHandle> Identified for PlainNode<H> {
    fn __lithia_node_id(&self) -> NodeId {
        self.place.id()
    }

    fn __lithia_held_stamp(&self) -> HeldStamp {
        self.place.handle().held_stamp()
    }
}

impl<K: NodeValue> Writable for PlainNode<SourceHandle<K>> {
    type Value = K;

    #[track_caller]
    fn set(&self, value: K) {
        set_at(&self.place, value)
    }

    #[track_caller]
    fn try_set(&self, value: K) -> Result<(), SetError<K>> {
        try_set_at(&self.place, value)
    }

    #[track_caller]
    fn load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) {
        load_at(&self.place, future)
    }

    #[track_caller]
    fn try_load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) -> Result<(), DisposedError> {
        try_load_at(&self.place, future)
    }
}

impl<K: NodeValue> InPlaceMutable for PlainNode<SourceHandle<K>> {
    #[track_caller]
    fn __lithia_try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), DisposedError> {
        self.place.write(true, f)
    }

    #[track_caller]
    fn __lithia_panic_if_ghost(&self) {
        self.place.panic_if_ghost()
    }
}

impl<K: NodeValue> InPlaceMutable for SourceHandle<K> {
    #[track_caller]
    fn __lithia_try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), DisposedError> {
        self.node.inner.__lithia_try_update(f)
    }

    #[track_caller]
    fn __lithia_panic_if_ghost(&self) {
        self.node.inner.__lithia_panic_if_ghost()
    }
}

macro_rules! node_capabilities {
    ($($ty:ident),+) => {$(
        impl<K: NodeValue> Reflow for PlainNode<$ty<K>> {
            fn __lithia_reflow_node(&self) -> NodeHandle {
                self.place.handle()
            }
        }

        impl<K: NodeValue> Dispose for PlainNode<$ty<K>> {
            fn __lithia_dispose_node(&self) -> NodeHandle {
                self.place.handle()
            }
        }

        impl<K: NodeValue> Scopable for PlainNode<$ty<K>> {
            fn __lithia_scope(&self) {
                crate::engine::lifetime::support::edges::mark_scoped(&self.place.handle());
            }
        }

        impl<K: NodeValue> Scopable for $ty<K> {
            fn __lithia_scope(&self) {
                self.node.inner.__lithia_scope();
            }
        }
    )+};
}

node_capabilities!(SourceHandle, DerivedHandle);

impl<T: TraceableOrigin> NodeOf<T> {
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
impl<T: TraceableOrigin<Inner = PlainNode<T>> + PlainHostHandle> NodeOf<T> {
    /// The node that schedules it: this one, or an output's host-node.
    pub(crate) fn as_node(&self) -> &dyn crate::engine::graph::node::AnyNode {
        self.inner.place.as_node()
    }

    /// That node, type-erased.
    pub(crate) fn erased(&self) -> crate::engine::graph::node::NodeRef {
        self.inner.place.erased()
    }

    /// The node itself, for a handle to a node's own value.
    pub(crate) fn typed(&self) -> Option<&crate::engine::graph::node::TypedNodeRef<T::Value>> {
        match &self.inner.place {
            crate::engine::graph::place::ValueLocation::Node(node) => Some(node),
            crate::engine::graph::place::ValueLocation::Output(..) => None,
        }
    }
}

/// A copy of `old` changed by `f`, the value `modify` publishes.
fn modified<K: Clone>(old: &K, f: impl FnOnce(&mut K)) -> K {
    let mut copy: K = old.clone();
    f(&mut copy);
    copy
}

// One impl for every handle's `node`: what it holds decides which methods it has, as the type's table says. A
// node's own handle's holds the node itself; a sub-graph's and a named type's hold its host-node's handle, and
// read and write as it does, while the sub-graph keeps its own methods for its sub-nodes (spec §3.3, §3.7).
impl<T: TraceableOrigin> NodeOf<T> {
    /// The node's state, as a reader that reruns a child only when it changes.
    /// `node!(|count.node.state() as state| *state.get() == State::Pending)`
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    pub fn state(&self) -> StateReader
    where
        T::Inner: Metadata,
    {
        Metadata::state(&self.inner)
    }

    /// The node's error, its latest failure until its next success, as a reader as `state()` gives.
    /// `if let Some(failure) = &*count.node.error().get() { eprintln!("{failure}"); }`
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    pub fn error(&self) -> ErrorReader
    where
        T::Inner: Metadata,
    {
        Metadata::error(&self.inner)
    }

    /// Where the node was created, with its name and node path; an output has its own, at the same call
    /// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)). `eprintln!("made at {}", count.node.site());`
    pub fn site(&self) -> &'static Site
    where
        T::Inner: Metadata,
    {
        Metadata::site(&self.inner)
    }

    /// The node's identity, as its handle's `id()` gives it; an output has its own
    /// ([spec §5.1](https://lilybw.com/lithia/spec/#51-identity-and-site)). `assert_eq!(count.node.id(), count.id());`
    pub fn id(&self) -> NodeId
    where
        T::Inner: Identified,
    {
        Identified::id(&self.inner)
    }

    /// The node's current value. Panics if it is a ghost under `disposed: FAIL`.
    #[track_caller]
    pub fn get(&self) -> Ref<<T::Inner as Readable>::Value>
    where
        T::Inner: Readable,
    {
        Readable::get(&self.inner)
    }

    /// The node's current value, or `Err(DisposedError)` where `get` would panic.
    #[must_use = "a read has no effect; use the value or drop the call"]
    pub fn try_get(&self) -> Result<Ref<<T::Inner as Readable>::Value>, DisposedError>
    where
        T::Inner: Readable,
    {
        Readable::try_get(&self.inner)
    }

    /// Calls `f` with the current value, borrowed; `f` may not write nodes. Panics like `get`.
    /// `let label: String = name.node.with(|name: &String| name.to_uppercase());`
    #[track_caller]
    pub fn with<R>(&self, f: impl FnOnce(&<T::Inner as Readable>::Value) -> R) -> R
    where
        T::Inner: Readable,
    {
        Readable::with(&self.inner, f)
    }

    /// Stream of the node's values from now on: the current value first, then each change.
    #[must_use = "a stream does nothing unless polled"]
    pub fn changes(&self) -> Changes<<T::Inner as Readable>::Value>
    where
        T::Inner: Readable,
    {
        Readable::changes(&self.inner)
    }

    /// Replaces the node's value; every read sees it immediately. Panics on a ghost; does nothing on an ended node.
    #[track_caller]
    pub fn set(&self, value: <T::Inner as Writable>::Value)
    where
        T::Inner: Writable,
    {
        Writable::set(&self.inner, value);
    }

    /// Like `set`, but hands the value back in `Err(SetError(value))` on a ghost or a node that has ended.
    #[track_caller]
    pub fn try_set(&self, value: <T::Inner as Writable>::Value) -> Result<(), SetError<<T::Inner as Writable>::Value>>
    where
        T::Inner: Writable,
    {
        Writable::try_set(&self.inner, value)
    }

    /// Sets the value `future` gives once it is there; a later write drops it. Panics on a ghost or without a tokio
    /// runtime; does nothing on a node that has ended. `page.node.load(fetch(url));`
    #[track_caller]
    pub fn load(&self, future: impl IntoFuture<Output = <T::Inner as Writable>::Value, IntoFuture: Send + 'static>)
    where
        T::Inner: Writable,
    {
        Writable::load(&self.inner, future);
    }

    /// Like `load`, but drops the future and returns `Err(DisposedError)` on a ghost or a node that has ended.
    /// `if page.node.try_load(fetch(url)).is_err() { return; }`
    #[track_caller]
    pub fn try_load(
        &self,
        future: impl IntoFuture<Output = <T::Inner as Writable>::Value, IntoFuture: Send + 'static>,
    ) -> Result<(), DisposedError>
    where
        T::Inner: Writable,
    {
        Writable::try_load(&self.inner, future)
    }

    /// Replaces the node's value with `f(&old)` under its write lock. Panics on a ghost; does nothing on an ended node.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&<T::Inner as Writable>::Value) -> <T::Inner as Writable>::Value)
    where
        T::Inner: InPlaceMutable,
    {
        if self.inner.__lithia_try_update(f).is_err() {
            self.inner.__lithia_panic_if_ghost();
        }
    }

    /// Like `update`, but returns `Err(DisposedError)` on a ghost or a node that has ended.
    #[track_caller]
    pub fn try_update(
        &self,
        f: impl FnOnce(&<T::Inner as Writable>::Value) -> <T::Inner as Writable>::Value,
    ) -> Result<(), DisposedError>
    where
        T::Inner: InPlaceMutable,
    {
        self.inner.__lithia_try_update(f)
    }

    /// Mutates a copy of the node's value in place and publishes it, as `update` does.
    /// `history.node.modify(|v: &mut Vec<u32>| v.push(1));`
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut <T::Inner as Writable>::Value))
    where
        T::Inner: InPlaceMutable,
        <T::Inner as Writable>::Value: Clone,
    {
        self.update(move |old: &<T::Inner as Writable>::Value| modified(old, f));
    }

    /// Like `modify`, but returns `Err(DisposedError)` on a ghost or a node that has ended.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut <T::Inner as Writable>::Value)) -> Result<(), DisposedError>
    where
        T::Inner: InPlaceMutable,
        <T::Inner as Writable>::Value: Clone,
    {
        self.try_update(move |old: &<T::Inner as Writable>::Value| modified(old, f))
    }

    /// Lets the node live by its handles alone, its sub-nodes' and its readers' included, for good, as the handle's
    /// `scoped()` does, borrowing it ([spec §10.2]). `let rect = node!(w: 2u32, h: 3u32); rect.node.scope();`
    ///
    /// [spec §10.2]: https://lilybw.com/lithia/spec/#102-keeping-effects-alive-and-stopping-them-early
    pub fn scope(&self)
    where
        T::Inner: Scopable,
    {
        self.inner.__lithia_scope();
    }

    /// The host-node's handle, which this node holds: a `DerivedHandle<T>` for a derived host-node ([spec §3.7]).
    /// `let host: DerivedHandle<u32> = split.node.handle().clone();`
    ///
    /// [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
    pub fn handle(&self) -> &T::Inner
    where
        T: SubGraphType,
    {
        &self.inner
    }
}

/// A sub-graph's subtles, which its struct's `SubGraphType` names
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
impl<T: TraceableOrigin + SubGraphType> NodeOf<T> {
    /// The names of the sub-graph's subtles, its sub-nodes, in the order they are declared: `SubGraphType::SUBTLE_NAMES`.
    /// `assert_eq!(node!(w: 2u32, h: 3u32).node.subtle_names(), ["w", "h"]);`
    pub fn subtle_names(&self) -> &'static [&'static str] {
        T::SUBTLE_NAMES
    }
}

impl<T: TraceableOrigin> sealed::Sealed for NodeOf<T> {}

/// A `node` reflows as the handle it holds does: `lithia::reflow(&count.node)`
/// ([spec §3.5](https://lilybw.com/lithia/spec/#35-free-functions)).
impl<T: TraceableOrigin> Reflow for NodeOf<T>
where
    T::Inner: Reflow,
{
    fn __lithia_reflow_node(&self) -> NodeHandle {
        self.inner.__lithia_reflow_node()
    }
}

/// A `node` is disposed of as the handle it holds is: `lithia::dispose(&count.node)`
/// ([spec §3.5](https://lilybw.com/lithia/spec/#35-free-functions)).
impl<T: TraceableOrigin> Dispose for NodeOf<T>
where
    T::Inner: Dispose,
{
    fn __lithia_dispose_node(&self) -> NodeHandle {
        self.inner.__lithia_dispose_node()
    }
}

impl<H: PlainHostHandle> fmt::Debug for PlainNode<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        crate::api::handle::debug_node(f, "NodeOf", &self.place)
    }
}

/// Formats as the handle it holds does: by the node's id, creator, state and site, never its value.
impl<T: TraceableOrigin> fmt::Debug for NodeOf<T>
where
    T::Inner: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.inner, f)
    }
}
