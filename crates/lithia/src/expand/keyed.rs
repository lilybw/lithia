// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed creation: a run reclaims the node its creator's previous run created with the same key (spec §10.1).

use std::any::{Any, TypeId};
use std::hash::Hash;
use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::Identified;
use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{Equals, Options, Policies};
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::keyed::{
    CapturedComparisonInputs, DynKey, Edges, Key, KeyDetector, KeyedChangeDetector, StoredInput, edges_of,
};
use crate::engine::graph::node::{AnyNode, NodeRef, TypedNodeRef};
use crate::engine::graph::outputs::{OutputShape, typed_cell};
use crate::engine::graph::parts::{Edge, KeyAndCapturedInputs};
use crate::engine::graph::place::ValueLocation;
use crate::engine::protocol::reclaim::{mark_decided, reclaim};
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

/// A captured value borrowed for change detection. `(&&&&DetectTarget(&row)).__lithia_probe()`
#[doc(hidden)]
pub struct DetectTarget<'a, T: ?Sized>(pub &'a T);

/// A handle compares by its node.
#[doc(hidden)]
pub struct HandleDetector(NodeId);

/// A value compares with `PartialEq`.
#[doc(hidden)]
pub struct EqDetector<'a, T>(&'a T);

/// An `Arc` without `PartialEq` compares by pointer.
#[doc(hidden)]
pub struct ArcDetector<'a, T: ?Sized>(&'a Arc<T>);

/// A value with no `PartialEq` the macro can see never compares equal.
#[doc(hidden)]
pub struct OpaqueDetector;

impl KeyedChangeDetector for HandleDetector {
    fn matches(&self, stored: &(dyn Any + Send + Sync)) -> bool {
        stored.downcast_ref::<NodeId>() == Some(&self.0)
    }

    fn keep(&self) -> Option<StoredInput> {
        Some(Box::new(self.0))
    }
}

impl<T: PartialEq + Clone + Send + Sync + 'static> KeyedChangeDetector for EqDetector<'_, T> {
    fn matches(&self, stored: &(dyn Any + Send + Sync)) -> bool {
        stored.downcast_ref::<T>() == Some(self.0)
    }

    fn keep(&self) -> Option<StoredInput> {
        Some(Box::new(self.0.clone()))
    }
}

impl<T: ?Sized + Send + Sync + 'static> KeyedChangeDetector for ArcDetector<'_, T> {
    fn matches(&self, stored: &(dyn Any + Send + Sync)) -> bool {
        stored.downcast_ref::<Arc<T>>().is_some_and(|stored: &Arc<T>| Arc::ptr_eq(stored, self.0))
    }

    fn keep(&self) -> Option<StoredInput> {
        Some(Box::new(self.0.clone()))
    }
}

impl KeyedChangeDetector for OpaqueDetector {
    fn matches(&self, _stored: &(dyn Any + Send + Sync)) -> bool {
        false
    }

    fn keep(&self) -> Option<StoredInput> {
        None
    }
}

/// First choice: a handle.
#[doc(hidden)]
pub trait DetectViaHandle {
    fn __lithia_probe(&self) -> HandleDetector;
}

impl<T: Identified> DetectViaHandle for &&&DetectTarget<'_, T> {
    fn __lithia_probe(&self) -> HandleDetector {
        HandleDetector(self.0.__lithia_node_id())
    }
}

/// Second choice: a value with `PartialEq`.
#[doc(hidden)]
pub trait DetectViaEq<'a, T> {
    fn __lithia_probe(&self) -> EqDetector<'a, T>;
}

impl<'a, T: PartialEq + Clone + Send + Sync + 'static> DetectViaEq<'a, T> for &&DetectTarget<'a, T> {
    fn __lithia_probe(&self) -> EqDetector<'a, T> {
        EqDetector(self.0)
    }
}

/// Third choice: an `Arc`, by pointer.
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
        OpaqueDetector
    }
}

/// A node reclaimed by key, typed, and a new outside handle to it.
#[doc(hidden)]
pub struct Reclaimed<K: NodeValue>(pub(crate) TypedNodeRef<K>, DerivedHandle<K>);

impl<K: NodeValue> Reclaimed<K> {
    /// A new outside handle to the reclaimed derived node, which takes the creation's comparator.
    pub fn derived(self, options: Options<K>, default_comparator: PickDefaultComparator<K>) -> DerivedHandle<K> {
        self.adopt(options.or_implicit(default_comparator));
        self.1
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
        if let Some(old) = self.0.adopt_equals(options.equals) {
            old.release(self.0.as_node().identity().runtime());
        }
        mark_decided(&self.0);
    }
}

/// What a keyed creation found in its creator's holdover.
#[doc(hidden)]
pub enum KeyedLookupOutcome<K: NodeValue> {
    /// A node with equal inputs: used as it is.
    ReclaimUnchanged(Reclaimed<K>),
    /// A node whose inputs changed: it takes the new ones and reruns.
    ReclaimChanged(Reclaimed<K>),
    /// Nothing to reclaim: a new node is created with the key.
    CreateFresh,
}

/// What `Options::keyed` carries to node creation.
pub(crate) struct GivenKey {
    pub(crate) reclaimed: Option<NodeRef>,
    value: Arc<dyn DynKey>,
    pub(crate) inputs: CapturedComparisonInputs,
}

impl GivenKey {
    pub(crate) fn new<K: NodeValue, T>(
        reclaim_or_create: KeyedLookupOutcome<K>,
        key: KeyArg<T>,
        inputs: CapturedComparisonInputs,
    ) -> GivenKey {
        let reclaimed: Option<NodeRef> = match reclaim_or_create {
            KeyedLookupOutcome::ReclaimUnchanged(Reclaimed(node, _))
            | KeyedLookupOutcome::ReclaimChanged(Reclaimed(node, _)) => Some(node),
            KeyedLookupOutcome::CreateFresh => None,
        };
        GivenKey { reclaimed, value: key.into_shared(), inputs }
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

/// Looks up a keyed node by `key`; a plain source, `by_value`, is the same if its value matches `probes`, any other node
/// if what its body captured does (spec §10.1, Keyed nodes).
fn reclaim_or_create<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    by_value: bool,
    shape: &Policies,
    outputs: &[OutputShape],
    edges: &[Edge],
    probes: &[&dyn KeyedChangeDetector],
) -> KeyedLookupOutcome<K> {
    let Some(node) = reclaim(key.0, TypeId::of::<K>(), shape, outputs, edges) else {
        return KeyedLookupOutcome::CreateFresh;
    };
    let node: TypedNodeRef<K> = typed(node);
    let same: bool = if by_value {
        node.value().load().is_some_and(|current: crate::Ref<K>| {
            probes.iter().all(|probe: &&dyn KeyedChangeDetector| probe.matches(&*current))
        })
    } else {
        // Compared with the lock released, as that runs user code, which may dispose of the node's creator.
        let captured: Option<CapturedComparisonInputs> =
            node.keyed().and_then(|keyed: &KeyAndCapturedInputs| keyed.captured.lock().clone());
        captured.is_some_and(|captured: CapturedComparisonInputs| {
            let same: bool = captured.matches(probes);
            captured.release(node.as_node().identity().runtime());
            same
        })
    };
    // Its handle is counted in first: a node that can still run then goes on.
    let handle: DerivedHandle<K> = DerivedHandle::outside(&ValueLocation::Node(node.clone()));
    if same && !node.as_node().runs_no_more() {
        KeyedLookupOutcome::ReclaimUnchanged(Reclaimed(node, handle))
    } else {
        KeyedLookupOutcome::ReclaimChanged(Reclaimed(node, handle))
    }
}

/// Looks up a keyed derived node; `probes` are its captures, `reads` the sub-nodes its layer reads. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_derived<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    shape: &Policies,
    outputs: &[OutputShape],
    deps: &[NodeHandle],
    probes: &[&dyn KeyedChangeDetector],
    reads: Option<&[Vec<SubNode>]>,
) -> KeyedLookupOutcome<K> {
    // What the dependencies read of each parent, or what a crate's layer names (spec §7.6, Access).
    let edges: Edges = edges_of(deps, reads);
    reclaim_or_create(key, false, shape, outputs, &edges, probes)
}

/// Looks up a keyed source node with a block, async or one that emits; `probes` are its captures. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_source_block<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    shape: &Policies,
    outputs: &[OutputShape],
    probes: &[&dyn KeyedChangeDetector],
) -> KeyedLookupOutcome<K> {
    reclaim_or_create(key, false, shape, outputs, &[], probes)
}

/// Looks up a keyed source node; `probe` is its new value. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_source<K: NodeValue>(
    key: &KeyLookupArg<'_>,
    shape: &Policies,
    probe: &dyn KeyedChangeDetector,
) -> KeyedLookupOutcome<K> {
    reclaim_or_create(key, true, shape, &[], &[], &[probe])
}
