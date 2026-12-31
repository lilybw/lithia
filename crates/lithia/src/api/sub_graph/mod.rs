// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!` returns for a host-node: its handle, with its sub-nodes as fields (spec §3.7).

pub(crate) mod named;

use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

use crate::api::handle::changes::Changes;
use crate::api::handle::node_of::{NodeOf, TraceableOrigin};
use crate::api::handle::{
    Accessor, DerivedHandle, Dispose, NodeHandle, Readable, Reflow, Setter, SourceHandle, Writable,
};
use crate::engine::graph::ids::NodeId;
use crate::{DisposedError, NodeValue, Ref, SetError};

/// A host-node's handle `N`, held by its `node`, and its sub-nodes `F`, a struct `node!` defines, reached by `Deref`.
/// `let rect = node!(w: 2u32, h: 3u32); rect.w.set(4); rect.node.set(()); let w: &SourceHandle<u32> = &rect.w;`
pub struct SubGraph<N, F> {
    /// The host-node, the sub-graph's reserved sub-node: everything about the node itself ([spec §3.3], [§3.7]).
    ///
    /// [spec §3.3]: https://lilybw.com/lithia/spec/#33-nodes-and-views
    /// [§3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
    pub node: NodeOf<SubGraph<N, F>>,
    subs: F,
}

/// A sub-graph's `node` holds its host-node's handle.
impl<N, F> TraceableOrigin for SubGraph<N, F> {
    type Inner = N;
}

/// The sub-nodes of a sub-graph, as `node!` declares them; hidden, implemented by its expansion.
#[doc(hidden)]
pub trait SubNodes: Clone + Send + Sync + 'static {
    /// Flags each sub-node's handle as one a `move` body takes over (spec §4.2).
    fn __lithia_move_dep(&self, read_only: bool);
    /// Calls `each` with every node its sub-nodes reach.
    fn __lithia_each_node(&self, each: &mut dyn FnMut(NodeHandle));
    /// Records each sub-node as one a body reaching it by a field path may write.
    fn __lithia_field(&self);
}

/// A handle's read-only and set-only views, as a sub-graph's `accessor()` and `setter()` map it (spec §3.7).
#[doc(hidden)]
pub trait HandleViews {
    /// The read-only view: an `Accessor` for a node, the handle itself for a sub-graph's view of it.
    type Accessor;
    /// The set-only view: a `Setter` for a source node, an `Unsettable` otherwise.
    type Setter;
    /// Makes the read-only view.
    fn accessor_view(&self) -> Self::Accessor;
    /// Makes the set-only view.
    fn setter_view(&self) -> Self::Setter;
}

/// The views of a sub-graph's sub-nodes, each field mapped by `HandleViews`; implemented by `node!`'s expansion.
#[doc(hidden)]
pub trait SubViews {
    /// The sub-nodes, read-only.
    type Accessors;
    /// The sub-nodes, set-only.
    type Setters;
    /// Maps each sub-node to its read-only view.
    fn accessors(&self) -> Self::Accessors;
    /// Maps each sub-node to its set-only view.
    fn setters(&self) -> Self::Setters;
}

/// Stands in a sub-graph's `setter()` for a sub-node that cannot be set, a derived node or an accessor:
/// `node!(w: 2u32, area: |w| *w.get() * 2).setter().area` is an `Unsettable<u32>` ([spec §3.7]).
///
/// [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
pub struct Unsettable<K> {
    id: NodeId,
    value: PhantomData<fn() -> K>,
}

impl<K> Clone for Unsettable<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K> Copy for Unsettable<K> {}

impl<K> fmt::Debug for Unsettable<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Unsettable")
    }
}

impl<K> Unsettable<K> {
    fn new(id: NodeId) -> Self {
        Unsettable { id, value: PhantomData }
    }

    /// The identity of the node it stands for, which holds no handle of it ([spec §5.1]).
    /// `assert_eq!(rect.setter().area.id(), rect.area.id());`
    ///
    /// [spec §5.1]: https://lilybw.com/lithia/spec/#51-identity-and-site
    pub fn id(&self) -> NodeId {
        self.id
    }
}

impl<K> crate::api::handle::sealed::Sealed for Unsettable<K> {}

impl<K> crate::api::handle::Identified for Unsettable<K> {
    fn __lithia_node_id(&self) -> NodeId {
        self.id
    }
}

impl<K: NodeValue> HandleViews for SourceHandle<K> {
    type Accessor = Accessor<K>;
    type Setter = Setter<K>;
    fn accessor_view(&self) -> Accessor<K> {
        self.accessor()
    }
    fn setter_view(&self) -> Setter<K> {
        self.setter()
    }
}

// A read-only view holds a derived node as its `Accessor`, which neither disposes, reflows nor scopes it (spec §3.3).
impl<K: NodeValue> HandleViews for DerivedHandle<K> {
    type Accessor = Accessor<K>;
    type Setter = Unsettable<K>;
    fn accessor_view(&self) -> Accessor<K> {
        self.accessor()
    }
    fn setter_view(&self) -> Unsettable<K> {
        Unsettable::new(self.id())
    }
}

impl<K: NodeValue> HandleViews for Accessor<K> {
    type Accessor = Accessor<K>;
    type Setter = Unsettable<K>;
    fn accessor_view(&self) -> Accessor<K> {
        self.clone()
    }
    fn setter_view(&self) -> Unsettable<K> {
        Unsettable::new(self.id())
    }
}

impl<N: HandleViews, F: SubViews> HandleViews for SubGraph<N, F> {
    type Accessor = SubGraph<N::Accessor, F::Accessors>;
    type Setter = SubGraph<N::Setter, F::Setters>;
    fn accessor_view(&self) -> Self::Accessor {
        self.accessor()
    }
    fn setter_view(&self) -> Self::Setter {
        self.setter()
    }
}

/// What `node!`, or `types!()` for a named type, tells of a sub-graph's struct: its name, node path and subtles.
/// `fn path<G: SubGraphType>(_: &G) -> &'static str { G::PATH }` reads it for any sub-graph ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub trait SubGraphType {
    /// The struct's stable name, from where its call stands: `MakeStorePos` for `let pos` in `fn make_store`.
    const NAME: &'static str;
    /// The node path, lithia's variant of a URL for nodes: the call, then each field below it, as
    /// `app::store::make_store@pos.size.w`.
    const PATH: &'static str;
    /// The names of the subtles, the sub-graph's sub-nodes, in the order they are declared.
    const SUBTLE_NAMES: &'static [&'static str];
}

/// A sub-graph tells what its struct does, so code generic over `SubGraphType` takes a named sub-graph and an unnamed
/// one alike: `path(&node!(w: 2u32))` and `path(&pos)` ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
impl<N, F: SubGraphType> SubGraphType for SubGraph<N, F> {
    const NAME: &'static str = F::NAME;
    const PATH: &'static str = F::PATH;
    const SUBTLE_NAMES: &'static [&'static str] = F::SUBTLE_NAMES;
}

// Everything about the host-node itself is its `node`'s; the sub-graph's own methods are about all its nodes
// (spec §3.7).
impl<N, F> SubGraph<N, F> {
    /// The sub-graph of `host` and its sub-nodes `subs`.
    pub(crate) fn from_parts(host: N, subs: F) -> SubGraph<N, F> {
        SubGraph { node: NodeOf { inner: host }, subs }
    }

    /// The host-node's handle and the sub-nodes, apart.
    pub fn into_parts(self) -> (N, F) {
        (self.node.inner, self.subs)
    }
}

impl<N: HandleViews, F: SubViews> SubGraph<N, F> {
    /// The sub-graph read-only: each node as its `Accessor`, nested sub-graphs alike ([spec §3.7]).
    /// `let view = node!(w: 2u32, h: 3u32).accessor(); let w: &Accessor<u32> = &view.w;`
    ///
    /// [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
    #[must_use = "an accessor dropped at once anchors and lets go of its nodes for nothing"]
    pub fn accessor(&self) -> SubGraph<N::Accessor, F::Accessors> {
        SubGraph { node: NodeOf { inner: self.node.inner.accessor_view() }, subs: self.subs.accessors() }
    }

    /// The sub-graph set-only: each source node as its `Setter`, any other an `Unsettable` ([spec §3.7]).
    /// `let set = node!(w: 2u32, h: 3u32).setter(); set.w.set(4);`
    ///
    /// [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
    #[must_use = "a setter dropped at once anchors and lets go of its nodes for nothing"]
    pub fn setter(&self) -> SubGraph<N::Setter, F::Setters> {
        SubGraph { node: NodeOf { inner: self.node.inner.setter_view() }, subs: self.subs.setters() }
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
        SubGraph { node: NodeOf { inner: self.node.inner.clone() }, subs: self.subs.clone() }
    }
}

/// The ids of a sub-graph's subtles, each by its name, as its `Debug` shows them; implemented by `node!`'s expansion.
#[doc(hidden)]
pub trait SubtleIds {
    /// Calls `each` with each subtle's name and id, in the order they are declared.
    fn __lithia_ids(&self, each: &mut dyn FnMut(&'static str, NodeId));

    /// The stamp of the subtle that changed last.
    fn __lithia_held_stamp(&self) -> crate::api::handle::HeldStamp;
}

/// Shows the sub-graph's name, its host-node's id and each subtle's, and no value
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)): `MakeRect { node: NodeId(3), w: NodeId(4), h: NodeId(5) }`.
impl<N: crate::api::handle::Identified, F: SubGraphType + SubtleIds> fmt::Debug for SubGraph<N, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown: fmt::DebugStruct<'_, '_> = f.debug_struct(F::NAME);
        shown.field("node", &self.node.inner.__lithia_node_id());
        self.subs.__lithia_ids(&mut |name: &'static str, id: NodeId| {
            shown.field(name, &id);
        });
        shown.finish()
    }
}

/// A sub-graph's read-only view from the sub-graph, as its `accessor()` makes it ([spec §3.7]).
/// `let view: SubGraph<_, _> = (&rect).into();` is `rect.accessor()`.
///
/// [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
impl<N: HandleViews, F: SubViews> From<&SubGraph<N, F>> for SubGraph<N::Accessor, F::Accessors> {
    fn from(graph: &SubGraph<N, F>) -> Self {
        graph.accessor()
    }
}

/// Formats the host-node's value as its handle does; a node of fields, of value `()`, has none.
impl<N: fmt::Display, F> fmt::Display for SubGraph<N, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A sub-graph reads as its host-node (spec §3.3, §3.7).
        fmt::Display::fmt(&self.node.inner, f)
    }
}

impl<N: Readable, F: SubNodes> Readable for SubGraph<N, F> {
    type Value = N::Value;

    #[track_caller]
    fn get(&self) -> Ref<N::Value> {
        self.node.inner.get()
    }

    fn try_get(&self) -> Result<Ref<N::Value>, DisposedError> {
        self.node.inner.try_get()
    }

    fn changes(&self) -> Changes<N::Value> {
        self.node.inner.changes()
    }

    fn __lithia_node(&self) -> NodeHandle {
        self.node.inner.__lithia_node()
    }

    fn __lithia_each_node(&self, each: &mut dyn FnMut(NodeHandle)) {
        self.node.inner.__lithia_each_node(each);
        self.subs.__lithia_each_node(each);
    }

    fn __lithia_move_dep(&self, read_only: bool) {
        self.node.inner.__lithia_move_dep(read_only);
        self.subs.__lithia_move_dep(read_only);
    }
}

impl<N: Readable, F: SubNodes> SubGraph<N, F> {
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
            crate::expand::capture::record(self.node.inner.__lithia_node().node, true);
        }
        self.subs.__lithia_field();
    }
}

impl<K: NodeValue, F: SubNodes> Writable for SubGraph<SourceHandle<K>, F> {
    type Value = K;

    #[track_caller]
    fn set(&self, value: K) {
        self.node.inner.set(value);
    }

    #[track_caller]
    fn try_set(&self, value: K) -> Result<(), SetError<K>> {
        self.node.inner.try_set(value)
    }

    #[track_caller]
    fn load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) {
        self.node.inner.load(future);
    }

    #[track_caller]
    fn try_load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) -> Result<(), DisposedError> {
        self.node.inner.try_load(future)
    }
}

// A sub-graph's `setter()` view writes and reflows its host-node as the host's `Setter` does (spec §3.7).
impl<K: NodeValue, F: Send + Sync> Writable for SubGraph<Setter<K>, F> {
    type Value = K;

    #[track_caller]
    fn set(&self, value: K) {
        self.node.inner.set(value);
    }

    #[track_caller]
    fn try_set(&self, value: K) -> Result<(), SetError<K>> {
        self.node.inner.try_set(value)
    }

    #[track_caller]
    fn load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) {
        self.node.inner.load(future);
    }

    #[track_caller]
    fn try_load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) -> Result<(), DisposedError> {
        self.node.inner.try_load(future)
    }
}

impl<K: NodeValue, F: Send + Sync> Reflow for SubGraph<Setter<K>, F> {
    fn __lithia_reflow_node(&self) -> NodeHandle {
        self.node.inner.__lithia_reflow_node()
    }
}

impl<N: Readable + Reflow, F: SubNodes> Reflow for SubGraph<N, F> {
    fn __lithia_reflow_node(&self) -> NodeHandle {
        self.node.inner.__lithia_reflow_node()
    }
}

impl<N: Readable + Dispose, F: SubNodes> Dispose for SubGraph<N, F> {
    fn __lithia_dispose_node(&self) -> NodeHandle {
        self.node.inner.__lithia_dispose_node()
    }
}

// Sealed whatever it holds; each trait's impl above states which sub-graphs have it.
impl<N, F> crate::api::handle::sealed::Sealed for SubGraph<N, F> {}

impl<N: crate::api::handle::Identified, F: SubtleIds> crate::api::handle::Identified for SubGraph<N, F> {
    fn __lithia_node_id(&self) -> crate::engine::graph::ids::NodeId {
        self.node.inner.__lithia_node_id()
    }
    fn __lithia_held_stamp(&self) -> crate::api::handle::HeldStamp {
        self.node.inner.__lithia_held_stamp().max(self.subs.__lithia_held_stamp())
    }
}
