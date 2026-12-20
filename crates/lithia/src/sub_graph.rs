// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!` returns for a host-node: its handle, with its sub-nodes as fields (spec §3.7).

use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

use crate::changes::Changes;
use crate::graph::ids::NodeId;
use crate::handles::{Accessor, DerivedNode, Dispose, NodeHandle, Readable, Reflow, Setter, SourceNode, Writable};
use crate::node_of::{HasNode, NodeOf};
use crate::{Ghosted, NodeValue, Ref, Rejected};

/// A host-node's handle `N` and its sub-nodes `F`, a struct `node!` defines; reads, writes and dependencies go to `N`,
/// fields through `Deref`. `let rect = node!(w: 2u32, h: 3u32); rect.w.set(4); let w: &SourceNode<u32> = &rect.w;`
pub struct SubGraph<N, F> {
    /// The host-node, the sub-graph's reserved sub-node: its site and its own value (spec §3.3, §3.7).
    pub node: NodeOf<SubGraph<N, F>>,
    subs: F,
}

/// A sub-graph's `node` holds its host-node's handle.
impl<N, F> HasNode for SubGraph<N, F> {
    type Inner = N;
}

/// The sub-nodes of a sub-graph, as `node!` declares them; hidden, implemented by its expansion.
#[doc(hidden)]
pub trait SubNodes: Clone + Send + Sync + 'static {
    /// Flags each sub-node's handle as one a `move` body takes over (spec §4.2).
    fn __lithia_move_dep(&self, read_only: bool);
    /// Records each sub-node as one a body reaching it by a field path may write.
    fn __lithia_field(&self);
}

/// A handle's read-only and set-only views, as a sub-graph's `accessor()` and `setter()` map it (spec §3.7).
#[doc(hidden)]
pub trait View {
    /// The read-only view: an `Accessor` for a source node, the handle itself otherwise.
    type Accessor;
    /// The set-only view: a `Setter` for a source node, an `Unsettable` otherwise.
    type Setter;
    /// Makes the read-only view.
    fn accessor_view(&self) -> Self::Accessor;
    /// Makes the set-only view.
    fn setter_view(&self) -> Self::Setter;
}

/// The views of a sub-graph's sub-nodes, each field mapped by `View`; implemented by `node!`'s expansion.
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
/// `node!(w: 2u32, area: |w| *w.get() * 2).setter().area` is an `Unsettable<u32>` (spec §3.7).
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

    /// The identity of the node it stands for, which holds no handle of it (spec §5.1).
    /// `assert_eq!(rect.setter().area.id(), rect.area.id());`
    pub fn id(&self) -> NodeId {
        self.id
    }
}

impl<K> crate::expand::keyed::HandleId for Unsettable<K> {
    fn __lithia_node_id(&self) -> NodeId {
        self.id
    }
}

impl<K: NodeValue> View for SourceNode<K> {
    type Accessor = Accessor<K>;
    type Setter = Setter<K>;
    fn accessor_view(&self) -> Accessor<K> {
        self.accessor()
    }
    fn setter_view(&self) -> Setter<K> {
        self.setter()
    }
}

impl<K: NodeValue> View for DerivedNode<K> {
    type Accessor = DerivedNode<K>;
    type Setter = Unsettable<K>;
    fn accessor_view(&self) -> DerivedNode<K> {
        self.clone()
    }
    fn setter_view(&self) -> Unsettable<K> {
        Unsettable::new(self.id())
    }
}

impl<K: NodeValue> View for Accessor<K> {
    type Accessor = Accessor<K>;
    type Setter = Unsettable<K>;
    fn accessor_view(&self) -> Accessor<K> {
        self.clone()
    }
    fn setter_view(&self) -> Unsettable<K> {
        Unsettable::new(self.id())
    }
}

impl<N: View, F: SubViews> View for SubGraph<N, F> {
    type Accessor = SubGraph<N::Accessor, F::Accessors>;
    type Setter = SubGraph<N::Setter, F::Setters>;
    fn accessor_view(&self) -> Self::Accessor {
        self.accessor()
    }
    fn setter_view(&self) -> Self::Setter {
        self.setter()
    }
}

/// What `node!`, or `types!()` for a named type, tells of a sub-graph's struct: its name, node path, call and subtles.
/// `fn path<G: Generated>(_: &G) -> &'static str { G::PATH }` reads it for any sub-graph (spec §4.3).
pub trait Generated {
    /// The struct's stable name, from where its call stands: `MakeStorePos` for `let pos` in `fn make_store`.
    const NAME: &'static str;
    /// The node path: lithia's variant of a URL for nodes, as `app::store::make_store@pos.size.w`.
    const PATH: &'static str;
    /// Where the call is written, `file:line:column`; it moves with the code, so it is for messages only.
    const SITE: &'static str;
    /// The names of the subtles, the sub-graph's sub-nodes, in the order they are declared.
    const SUBTLES: &'static [&'static str];
}

/// A sub-graph tells what its struct does, so code generic over `Generated` takes a named sub-graph and
/// an unnamed one alike: `path(&node!(w: 2u32))` and `path(&pos)` (spec §4.3).
impl<N, F: Generated> Generated for SubGraph<N, F> {
    const NAME: &'static str = F::NAME;
    const PATH: &'static str = F::PATH;
    const SITE: &'static str = F::SITE;
    const SUBTLES: &'static [&'static str] = F::SUBTLES;
}

/// Makes the sub-graph of `host` and its sub-nodes `subs`.
#[doc(hidden)]
pub fn sub_graph<N, F: SubNodes>(host: N, subs: F) -> SubGraph<N, F> {
    SubGraph { node: NodeOf { inner: host }, subs }
}

/// A typed field's node, checked to hold `T`, whatever node its form makes (spec §3.7).
/// `let w: SourceNode<u64> = typed_field::<u64, _>(node!(2));`
#[doc(hidden)]
pub fn typed_field<T: NodeValue, R: Readable<Value = T>>(node: R) -> R {
    node
}

/// A value a named sub-graph's field holds as a handle: a handle as it is, a reference to one cloned (spec §4.3).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a named sub-graph's field holds a node's handle, and `{Self}` is neither a handle nor a reference to one",
    label = "not a handle",
    note = "a field takes a `SourceNode`, a `DerivedNode`, an `Accessor` or a sub-graph, or a reference to one, which it clones"
)]
pub trait OwnedHandle {
    /// The handle the field holds.
    type Handle;
    /// The handle itself, or a clone of the one referred to.
    fn __lithia_owned(self) -> Self::Handle;
}

macro_rules! owned_handle {
    ($($ty:ident),*) => {$(
        #[diagnostic::do_not_recommend]
        impl<K: NodeValue> OwnedHandle for $ty<K> {
            type Handle = $ty<K>;
            fn __lithia_owned(self) -> $ty<K> {
                self
            }
        }
    )*};
}

owned_handle!(SourceNode, DerivedNode, Accessor);

#[diagnostic::do_not_recommend]
impl<N, F> OwnedHandle for SubGraph<N, F> {
    type Handle = SubGraph<N, F>;
    fn __lithia_owned(self) -> SubGraph<N, F> {
        self
    }
}

/// A reference is cloned, since a named type has no lifetime for its fields to borrow by. The impls
/// above are each of a type that is no reference, so none overlaps this one.
#[diagnostic::do_not_recommend]
impl<H: OwnedHandle + Clone> OwnedHandle for &H {
    type Handle = H::Handle;
    fn __lithia_owned(self) -> H::Handle {
        H::__lithia_owned(H::clone(self))
    }
}

/// The handle a named sub-graph's field holds for `value`, a handle or a reference to one (spec §4.3).
/// `let y: DerivedNode<u32> = owned(&doubled);`
#[doc(hidden)]
pub fn owned<H: OwnedHandle>(value: H) -> H::Handle {
    value.__lithia_owned()
}

/// Records a sub-node a body reaches by a field path, as one it may write (spec §4.2).
#[doc(hidden)]
pub fn field_of<R: Readable>(sub: &R) {
    if crate::expand::capture::active() {
        crate::expand::capture::record(sub.__lithia_node().0, true);
    }
}

impl<N: crate::expand::keyed::HandleId, F> SubGraph<N, F> {
    /// The host-node's identity, as its handle's `id()` gives it (spec §5.1).
    /// `assert_eq!(rect.id(), rect.host().id());`
    pub fn id(&self) -> NodeId {
        self.node.inner.__lithia_node_id()
    }
}

impl<N, F> SubGraph<N, F> {
    /// The host-node's handle.
    pub fn host(&self) -> &N {
        &self.node.inner
    }

    /// The host-node's handle and the sub-nodes, apart.
    pub fn into_parts(self) -> (N, F) {
        (self.node.inner, self.subs)
    }
}

/// `Generated`'s constants, read from a sub-graph without naming its type (spec §4.3).
impl<N, F: Generated> SubGraph<N, F> {
    /// The stable name of the sub-graph's struct, `Generated::NAME`.
    pub fn name(&self) -> &'static str {
        F::NAME
    }

    /// The node path: lithia's variant of a URL for nodes, `Generated::PATH`, as `app::shop::make@pos`.
    pub fn path(&self) -> &'static str {
        F::PATH
    }

    /// Where its `node!` call is written, `Generated::SITE`, as `file:line:column`.
    pub fn site(&self) -> &'static str {
        F::SITE
    }

    /// The names of its subtles, its sub-nodes, in the order they are declared: `Generated::SUBTLES`.
    pub fn subtles(&self) -> &'static [&'static str] {
        F::SUBTLES
    }
}

impl<N: View, F: SubViews> SubGraph<N, F> {
    /// The sub-graph read-only: each source node as its `Accessor`, nested sub-graphs alike (spec §3.7).
    /// `let view = node!(w: 2u32, h: 3u32).accessor(); let w: &Accessor<u32> = &view.w;`
    #[must_use = "an accessor dropped at once anchors and lets go of its nodes for nothing"]
    pub fn accessor(&self) -> SubGraph<N::Accessor, F::Accessors> {
        SubGraph { node: NodeOf { inner: self.node.inner.accessor_view() }, subs: self.subs.accessors() }
    }

    /// The sub-graph set-only: each source node as its `Setter`, any other an `Unsettable` (spec §3.7).
    /// `let set = node!(w: 2u32, h: 3u32).setter(); set.w.set(4);`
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

impl<N: fmt::Debug, F> fmt::Debug for SubGraph<N, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubGraph").field("node", &self.node.inner).finish_non_exhaustive()
    }
}

/// Formats the host-node's value as its handle does; a node of fields, of value `()`, has none.
impl<N: fmt::Display, F> fmt::Display for SubGraph<N, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A sub-graph reads as its host-node (spec §3.3, §3.7).
        fmt::Display::fmt(&self.node.inner, f)
    }
}

impl<N: Readable, F: SubNodes> crate::handles::sealed::Sealed for SubGraph<N, F> {}

impl<N: Readable, F: SubNodes> Readable for SubGraph<N, F> {
    type Value = N::Value;

    #[track_caller]
    fn get(&self) -> Ref<N::Value> {
        self.node.inner.get()
    }

    fn try_get(&self) -> Result<Ref<N::Value>, Ghosted> {
        self.node.inner.try_get()
    }

    fn changes(&self) -> Changes<N::Value> {
        self.node.inner.changes()
    }

    fn __lithia_node(&self) -> NodeHandle {
        self.node.inner.__lithia_node()
    }

    fn __lithia_move_dep(&self, read_only: bool) {
        self.node.inner.__lithia_move_dep(read_only);
        self.subs.__lithia_move_dep(read_only);
    }
}

impl<N: Readable, F: SubNodes> SubGraph<N, F> {
    /// The host-node's current value. Panics if it is a ghost under `disposed: FAIL`.
    #[track_caller]
    pub fn get(&self) -> Ref<N::Value> {
        self.node.inner.get()
    }

    /// The host-node's current value, or `Err(Ghosted)` where `get` would panic.
    #[must_use = "a read has no effect; use the value or drop the call"]
    pub fn try_get(&self) -> Result<Ref<N::Value>, Ghosted> {
        self.node.inner.try_get()
    }

    /// Stream of the host-node's own values from now on.
    #[must_use = "a stream does nothing unless polled"]
    pub fn changes(&self) -> Changes<N::Value> {
        self.node.inner.changes()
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
            crate::expand::capture::record(self.node.inner.__lithia_node().0, true);
        }
        self.subs.__lithia_field();
    }
}

impl<K: NodeValue, F: SubNodes> Writable for SubGraph<SourceNode<K>, F> {
    type Value = K;

    #[track_caller]
    fn set(&self, value: K) {
        self.node.inner.set(value);
    }

    #[track_caller]
    fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        self.node.inner.try_set(value)
    }
}

impl<K: NodeValue, F: SubNodes> SubGraph<SourceNode<K>, F> {
    /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: K) {
        self.node.inner.set(value);
    }

    /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
    #[track_caller]
    pub fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        self.node.inner.try_set(value)
    }

    /// Replaces the host-node's value with `f` of the current one. Panics on a ghost.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&K) -> K) {
        self.node.inner.update(f);
    }

    /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        self.node.inner.try_update(f)
    }

    /// Mutates a copy of the host-node's value in place and publishes it. Panics on a ghost.
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut K))
    where
        K: Clone,
    {
        self.node.inner.modify(f);
    }

    /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), Ghosted>
    where
        K: Clone,
    {
        self.node.inner.try_modify(f)
    }

    /// Lets the host-node live by its handles alone, its sub-nodes' included (spec §10.2).
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        SubGraph { node: NodeOf { inner: self.node.inner.scoped() }, subs: self.subs }
    }
}

// A sub-graph's `setter()` view writes and reflows its host-node as the host's `Setter` does (spec §3.7).
impl<K: NodeValue, F: Send + Sync> crate::handles::sealed::Sealed for SubGraph<Setter<K>, F> {}

impl<K: NodeValue, F: Send + Sync> Writable for SubGraph<Setter<K>, F> {
    type Value = K;

    #[track_caller]
    fn set(&self, value: K) {
        self.node.inner.set(value);
    }

    #[track_caller]
    fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        self.node.inner.try_set(value)
    }
}

impl<K: NodeValue, F: Send + Sync> Reflow for SubGraph<Setter<K>, F> {
    fn __lithia_reflow_node(&self) -> NodeHandle {
        self.node.inner.__lithia_reflow_node()
    }
}

impl<K: NodeValue, F: Send + Sync> SubGraph<Setter<K>, F> {
    /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: K) {
        self.node.inner.set(value);
    }

    /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
    #[track_caller]
    pub fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
        self.node.inner.try_set(value)
    }
}

impl<K: NodeValue, F: SubNodes> SubGraph<DerivedNode<K>, F> {
    /// Lets the host-node live by its handles alone, its sub-nodes' included (spec §10.2).
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        SubGraph { node: NodeOf { inner: self.node.inner.scoped() }, subs: self.subs }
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

impl<N: crate::expand::keyed::HandleId, F> crate::expand::keyed::HandleId for SubGraph<N, F> {
    fn __lithia_node_id(&self) -> crate::graph::ids::NodeId {
        self.node.inner.__lithia_node_id()
    }
}
