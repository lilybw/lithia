// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed creation: a run reclaims the node its creator's previous run created with the same key (spec §10.1).

use std::any::TypeId;
use std::hash::Hash;
use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::{DerivedHandle, HeldStamp, Identified, NodeHandle, SourceHandle};
use crate::api::options::{Equals, Options, Policies};
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::keyed::{
    CapturedComparisonInputs, DynKey, Edges, Key, KeyDetector, KeyedChangeDetector, StoredInput, edges_of,
};
use crate::engine::graph::node::{AnyNode, NodeRef, TypedNodeRef};
use crate::engine::graph::outputs::{OutputShape, typed_cell};
use crate::engine::graph::parts::Edge;
use crate::engine::graph::place::ValueLocation;
use crate::engine::lifetime::handles::HeldAsByAHandle;
use crate::engine::protocol::reclaim::{adopt_comparator, mark_decided, reclaim, unclaim};
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::OutputIndex;
use crate::{NodeValue, Site};

/// A value `node!`'s `key` option accepts.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a node key",
    label = "used as `key` here",
    note = "a key must be `Hash + Eq + Send + Sync + 'static`, like a `HashMap` key shared across threads"
)]
pub trait NodeKey: Hash + Eq + Send + Sync + 'static {}

#[diagnostic::do_not_recommend]
impl<T: Hash + Eq + Send + Sync + 'static> NodeKey for T {}

/// A key value, checked against `NodeKey` once, where the key is written.
/// `let key: KeyArg<u64> = KeyArg::new(row.id);`
#[doc(hidden)]
pub struct KeyArg<T> {
    value: T,
    erase: fn(&T) -> &dyn DynKey,
    shared: fn(T) -> Arc<dyn DynKey>,
}

impl<T> KeyArg<T> {
    /// Wraps a key value.
    pub fn new(value: T) -> KeyArg<T>
    where
        T: NodeKey,
    {
        KeyArg { value, erase: |value: &T| value, shared: |value: T| Arc::new(value) }
    }

    /// The key, for a node of fields to give to each of its nodes.
    pub fn share(self) -> Arc<T> {
        Arc::new(self.value)
    }

    fn into_shared(self) -> Arc<dyn DynKey> {
        (self.shared)(self.value)
    }
}

/// A key looked up before anything is created; borrows the key value.
/// `KeyLookupArg::new(&__LITHIA_SITE, &__lithia_key)`
#[doc(hidden)]
pub struct KeyLookupArg<'a>(KeyDetector<'a>);

impl<'a> KeyLookupArg<'a> {
    /// Hashes the key with its site.
    pub fn new<T>(site: &'static Site, key: &'a KeyArg<T>) -> KeyLookupArg<'a> {
        let value: &'a dyn DynKey = (key.erase)(&key.value);
        KeyLookupArg(KeyDetector { site, hash: value.hash_at(site), value })
    }
}

/// What makes a captured handle the same as the one captured last (spec §4.7).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleComparison {
    /// That it is of the same node: a body names what it depends on.
    ByNode,
    /// That what it reads has not changed since either: the node's maker reads it as it evaluates the node's value.
    ByHeldValue,
}

/// A captured value borrowed for change detection. `(&&&&&DetectTarget(&row, ByNode)).__lithia_probe()`
#[doc(hidden)]
pub struct DetectTarget<'a, T: ?Sized>(pub &'a T, pub HandleComparison);

/// A handle compares by its node, and by when what it reads changed last where its value counts.
#[doc(hidden)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HandleDetector {
    node: NodeId,
    held: Option<HeldStamp>,
}

/// An `Arc` without `PartialEq` compares by pointer.
#[doc(hidden)]
pub struct ArcDetector<'a, T: ?Sized>(&'a Arc<T>);

/// A value with no `PartialEq` the macro can see never compares equal, unless it holds nothing, as a function's name
/// does, and is of the same type.
#[doc(hidden)]
pub struct OpaqueDetector {
    holds_nothing: Option<&'static str>,
}

impl KeyedChangeDetector for HandleDetector {
    fn keep(&self) -> Option<StoredInput> {
        Some(Box::new(*self))
    }
}

/// A value compares with `PartialEq`, borrowed text or a slice as the `String` or `Vec` made of it.
impl<B: ToOwned<Owned: PartialEq + Send + Sync + 'static> + ?Sized> KeyedChangeDetector for &B {
    fn keep(&self) -> Option<StoredInput> {
        Some(Box::new((*self).to_owned()))
    }
}

/// An `Arc` as it is kept: the same one is equal.
struct SharedInput<T: ?Sized>(Arc<T>);

impl<T: ?Sized> PartialEq for SharedInput<T> {
    fn eq(&self, other: &SharedInput<T>) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: ?Sized + Send + Sync + 'static> KeyedChangeDetector for ArcDetector<'_, T> {
    fn keep(&self) -> Option<StoredInput> {
        Some(Box::new(SharedInput(self.0.clone())))
    }
}

impl KeyedChangeDetector for OpaqueDetector {
    fn keep(&self) -> Option<StoredInput> {
        self.holds_nothing.map(|type_name: &'static str| -> StoredInput { Box::new(type_name) })
    }
}

/// First choice: a handle.
#[doc(hidden)]
pub trait DetectViaHandle {
    fn __lithia_probe(&self) -> HandleDetector;
}

impl<T: Identified> DetectViaHandle for &&&&DetectTarget<'_, T> {
    fn __lithia_probe(&self) -> HandleDetector {
        let held: Option<HeldStamp> = match self.1 {
            HandleComparison::ByNode => None,
            HandleComparison::ByHeldValue => Some(self.0.__lithia_held_stamp()),
        };
        HandleDetector { node: self.0.__lithia_node_id(), held }
    }
}

/// Second choice: a reference, as to text or a slice, by what it borrows.
#[doc(hidden)]
pub trait DetectViaBorrowed<'a, B: ?Sized> {
    fn __lithia_probe(&self) -> &'a B;
}

impl<'a, B: ToOwned<Owned: PartialEq + Send + Sync + 'static> + ?Sized> DetectViaBorrowed<'a, B>
    for &&&DetectTarget<'_, &'a B>
{
    fn __lithia_probe(&self) -> &'a B {
        self.0
    }
}

/// Third choice: a value with `PartialEq`.
#[doc(hidden)]
pub trait DetectViaEq<'a, T> {
    fn __lithia_probe(&self) -> &'a T;
}

impl<'a, T: PartialEq + Clone + Send + Sync + 'static> DetectViaEq<'a, T> for &&DetectTarget<'a, T> {
    fn __lithia_probe(&self) -> &'a T {
        self.0
    }
}

/// Fourth choice: an `Arc`, by pointer.
#[doc(hidden)]
pub trait DetectViaArc<'a, T: ?Sized> {
    fn __lithia_probe(&self) -> ArcDetector<'a, T>;
}

impl<'a, T: ?Sized + Send + Sync + 'static> DetectViaArc<'a, T> for &DetectTarget<'a, Arc<T>> {
    fn __lithia_probe(&self) -> ArcDetector<'a, T> {
        ArcDetector(self.0)
    }
}

/// Last choice: anything else.
#[doc(hidden)]
pub trait DetectViaOpaque {
    fn __lithia_probe(&self) -> OpaqueDetector;
}

impl<T: ?Sized> DetectViaOpaque for DetectTarget<'_, T> {
    fn __lithia_probe(&self) -> OpaqueDetector {
        let holds_nothing: bool = std::mem::size_of_val(self.0) == 0;
        OpaqueDetector { holds_nothing: holds_nothing.then(|| std::any::type_name_of_val(self.0)) }
    }
}

/// A node reclaimed by key, typed, and held until its new handle is made.
#[doc(hidden)]
pub struct Reclaimed<K: NodeValue>(TypedNodeRef<K>, HeldAsByAHandle);

impl<K: NodeValue> Reclaimed<K> {
    /// A new outside handle to the reclaimed derived node, which takes the creation's comparator.
    pub fn derived(self, options: Options<K>, default_comparator: PickDefaultComparator<K>) -> DerivedHandle<K> {
        self.adopt(options.or_implicit(default_comparator));
        DerivedHandle::outside(&ValueLocation::Node(self.0.clone()))
    }

    /// A new outside handle to the reclaimed source node, which takes the creation's comparator.
    pub fn source(self, options: Options<K>, default_comparator: PickDefaultComparator<K>) -> SourceHandle<K> {
        self.adopt(options.or_implicit(default_comparator));
        SourceHandle::outside(&ValueLocation::Node(self.0.clone()))
    }

    /// Gives the reclaimed node's output `out` the comparator the creation brings for it.
    pub fn output_equals<T: NodeValue>(
        &self,
        out: OutputIndex<T>,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) {
        let Some(index) = out.index() else { unreachable!("lithia: a node's own comparator given as an output's") };
        let node: &dyn AnyNode = self.0.as_node();
        typed_cell::<T>(node.outputs(), index)
            .adopt_comparator(Some(Equals::shared(equals)), node.identity().runtime());
    }

    fn adopt(&self, options: Options<K>) {
        adopt_comparator(&self.0, options.equals);
        mark_decided(&self.0);
    }
}

/// What a keyed creation found in its creator's holdover.
#[doc(hidden)]
pub enum KeyedLookupOutcome<K: NodeValue> {
    /// A node with equal inputs: used as it is.
    ReclaimUnchanged(Reclaimed<K>),
    /// A node and which of its inputs changed: it takes the new ones and reruns.
    ReclaimChanged(Reclaimed<K>, Vec<u32>),
    /// Nothing to reclaim: a new node is created with the key.
    CreateFresh,
}

/// What `Options::keyed` carries to node creation.
pub(crate) struct GivenKey {
    pub(crate) reclaimed: Option<HeldAsByAHandle>,
    /// Which inputs differ from those of the creation that made the node reclaimed.
    pub(crate) changed: Vec<u32>,
    /// Whether a block that ran in the creation gave the node nothing itself, which starts with its `init`.
    pub(crate) starts_with_init: bool,
    value: Arc<dyn DynKey>,
    pub(crate) inputs: CapturedComparisonInputs,
}

impl GivenKey {
    pub(crate) fn new<K: NodeValue, T>(
        reclaim_or_create: KeyedLookupOutcome<K>,
        key: KeyArg<T>,
        inputs: CapturedComparisonInputs,
    ) -> GivenKey {
        let (reclaimed, changed): (Option<HeldAsByAHandle>, Vec<u32>) = match reclaim_or_create {
            KeyedLookupOutcome::ReclaimUnchanged(Reclaimed(_, held)) => (Some(held), Vec::new()),
            KeyedLookupOutcome::ReclaimChanged(Reclaimed(_, held), changed) => (Some(held), changed),
            KeyedLookupOutcome::CreateFresh => (None, Vec::new()),
        };
        GivenKey { reclaimed, changed, starts_with_init: false, value: key.into_shared(), inputs }
    }

    pub(crate) fn key(self, site: &'static Site) -> (Key, CapturedComparisonInputs) {
        (Key::new(self.value, site), self.inputs)
    }
}

/// A reclaimed node, typed: the lookup matched its value type.
pub(crate) fn typed<K: NodeValue>(node: NodeRef) -> TypedNodeRef<K> {
    match crate::engine::graph::node::typed::<K>(&node) {
        Some(node) => node,
        None => unreachable!("lithia: a reclaimed node of the wrong value type"),
    }
}

/// Looks up a keyed node by `key`, unchanged if its creation captured the same as `inputs` (spec §10.1, Keyed nodes).
fn reclaim_or_create<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    shape: &Policies,
    outputs: &[OutputShape],
    edges: &[Edge],
    inputs: &CapturedComparisonInputs,
) -> KeyedLookupOutcome<K> {
    let Some(node) = reclaim(key.0, TypeId::of::<K>(), shape, outputs, edges) else {
        return KeyedLookupOutcome::CreateFresh;
    };
    let node: TypedNodeRef<K> = typed(node);
    // Counted in first: a node that can still run then goes on.
    let held: HeldAsByAHandle = HeldAsByAHandle::new(node.clone(), None);
    // Compared with the lock released, as that runs user code, which may dispose of the node's creator.
    let captured: Option<CapturedComparisonInputs> = node.as_node().reclaimed_by_key().captured.lock().clone();
    let changed: Option<Vec<u32>> = captured.map(|captured: CapturedComparisonInputs| {
        let changed: Vec<u32> = captured.changed(inputs);
        captured.release(node.as_node().identity().runtime());
        changed
    });
    match changed {
        Some(changed) if !node.as_node().runs_no_more() => match changed[..] {
            [] => KeyedLookupOutcome::ReclaimUnchanged(Reclaimed(node, held)),
            _ => KeyedLookupOutcome::ReclaimChanged(Reclaimed(node, held), changed),
        },
        // It is over, and has let go of its captures or is about to: a new node takes the key.
        _ => {
            unclaim(held.node());
            KeyedLookupOutcome::CreateFresh
        }
    }
}

/// Looks up a keyed derived node; `inputs` are its captures, `reads` the sub-nodes its layer reads. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_derived<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    shape: &Policies,
    outputs: &[OutputShape],
    deps: &[NodeHandle],
    inputs: &CapturedComparisonInputs,
    reads: Option<&[Vec<SubNode>]>,
) -> KeyedLookupOutcome<K> {
    // What the dependencies read of each parent, or what a crate's layer names (spec §7.6, Access).
    let edges: Edges = edges_of(deps, reads);
    reclaim_or_create(key, shape, outputs, &edges, inputs)
}

/// Looks up a keyed source node; `inputs` are what its value or block captures. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_source<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    shape: &Policies,
    outputs: &[OutputShape],
    inputs: &CapturedComparisonInputs,
) -> KeyedLookupOutcome<K> {
    reclaim_or_create(key, shape, outputs, &[], inputs)
}
