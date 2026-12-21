// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed creation: a run reclaims the node its creator's previous run created with the same key (spec §10.1).

use std::any::{Any, TypeId};
use std::hash::Hash;
use std::sync::Arc;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::handle::{DerivedNode, NodeHandle, SourceNode};
use crate::api::options::{Options, Policies};
use crate::engine::graph::header::Kind;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::keyed::{
    DynKey, Inputs, Key, KeyDetector, KeyedChangeDetector, ReadMasks, StoredInput, parent_ids, read_masks, same_reads,
};
use crate::engine::graph::node::{Node, NodeRef, TypedNodeRef};
use crate::engine::graph::parts::{AsyncSourceParts, DerivedParts, PlainSourceParts};
use crate::engine::graph::place::Place;
use crate::engine::protocol::reclaim::{decided, reclaim};
use crate::expand::options::PickEquals;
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
/// `KeyRef::new(&__LITHIA_SITE, &__lithia_key)`
#[doc(hidden)]
pub struct KeyRef<'a>(KeyDetector<'a>);

impl<'a> KeyRef<'a> {
    /// Hashes the key with its site.
    pub fn new<T>(site: &'static Site, key: &'a KeyArg<T>) -> KeyRef<'a> {
        let value: &'a dyn DynKey = (key.erase)(&key.value);
        KeyRef(KeyDetector { site, hash: value.hash_at(site), value })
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

/// Implemented by every handle type; a change detector compares handles by node. Generated types implement it by this
/// name.
pub use crate::api::handle::Identified as HandleId;

/// First choice: a handle.
#[doc(hidden)]
pub trait DetectViaHandle {
    fn __lithia_probe(&self) -> HandleDetector;
}

impl<T: HandleId> DetectViaHandle for &&&DetectTarget<'_, T> {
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

/// A node reclaimed by key, typed.
#[doc(hidden)]
pub struct Reclaimed<K: NodeValue>(pub(crate) TypedNodeRef<K>);

impl<K: NodeValue> Reclaimed<K> {
    /// A new outside handle to the reclaimed derived node, which takes the creation's comparator.
    pub fn derived(self, options: Options<K>, implicit: PickEquals<K>) -> DerivedNode<K> {
        self.adopt(options.or_implicit(implicit));
        DerivedNode::outside(&Place::Node(self.0.clone()))
    }

    /// A new outside handle to the reclaimed source node, which takes the creation's comparator.
    pub fn source(self, options: Options<K>, implicit: PickEquals<K>) -> SourceNode<K> {
        self.adopt(options.or_implicit(implicit));
        SourceNode::outside(&Place::Node(self.0.clone()))
    }

    fn adopt(&self, options: Options<K>) {
        if let Some(old) = self.0.adopt_equals(options.equals) {
            old.release(self.0.header().runtime.as_ref());
        }
        decided(&self.0);
    }
}

/// What a keyed creation found in its creator's holdover.
#[doc(hidden)]
pub enum Reclaim<K: NodeValue> {
    /// A node with equal inputs: used as it is.
    Same(Reclaimed<K>),
    /// A node whose inputs changed: it takes the new ones and reruns.
    Changed(Reclaimed<K>),
    /// Nothing to reclaim: a new node is created with the key.
    Fresh,
}

/// What `Options::keyed` carries to node creation.
pub(crate) struct Keyed {
    pub(crate) reclaimed: Option<NodeRef>,
    value: Arc<dyn DynKey>,
    pub(crate) inputs: Inputs,
}

impl Keyed {
    pub(crate) fn new<K: NodeValue, T>(reclaim_or_create: Reclaim<K>, key: KeyArg<T>, inputs: Inputs) -> Keyed {
        let reclaimed: Option<NodeRef> = match reclaim_or_create {
            Reclaim::Same(Reclaimed(node)) | Reclaim::Changed(Reclaimed(node)) => Some(node),
            Reclaim::Fresh => None,
        };
        Keyed { reclaimed, value: key.into_shared(), inputs }
    }

    pub(crate) fn key(self, site: &'static Site) -> (Key, Inputs) {
        (Key::new(self.value, site), self.inputs)
    }
}

pub(crate) fn typed<K: NodeValue>(node: NodeRef) -> TypedNodeRef<K> {
    let node: Arc<dyn Any + Send + Sync> = match node.into_any().downcast::<Node<K, PlainSourceParts>>() {
        Ok(node) => return node,
        Err(other) => other,
    };
    let node: Arc<dyn Any + Send + Sync> = match node.downcast::<Node<K, AsyncSourceParts>>() {
        Ok(node) => return node,
        Err(other) => other,
    };
    match node.downcast::<Node<K, DerivedParts>>() {
        Ok(node) => node,
        Err(_) => unreachable!("lithia: a reclaimed node of the wrong value type"),
    }
}

fn reclaim_or_create<K: NodeValue>(
    key: &KeyRef<'_>,
    kind: Kind,
    shape: &Policies,
    parent_ids: &[NodeId],
    masks: &ReadMasks<'_>,
    probes: &[&dyn KeyedChangeDetector],
) -> Reclaim<K> {
    let Some(node) = reclaim(key.0, kind, TypeId::of::<K>(), shape, parent_ids, masks) else {
        return Reclaim::Fresh;
    };
    let node: TypedNodeRef<K> = typed(node);
    // A node a crate gave masks passes the lookup without them; where they differ from these, the refresh lets it
    // go and makes the node anew, whatever its captures (spec §7.6, Access; §10.1, Keyed nodes).
    if node.header().reads_given() && !same_reads(node.header(), masks) {
        return Reclaim::Changed(Reclaimed(node));
    }
    let same: bool = if kind == Kind::Source {
        node.value().load().is_some_and(|current: crate::Ref<K>| {
            probes.iter().all(|probe: &&dyn KeyedChangeDetector| probe.matches(&*current))
        })
    } else {
        node.header().keyed.as_deref().is_some_and(|keyed: &crate::engine::graph::header::KeyedIdentity| {
            keyed.inputs.lock().as_ref().is_some_and(|inputs: &Inputs| inputs.matches(probes))
        })
    };
    if same { Reclaim::Same(Reclaimed(node)) } else { Reclaim::Changed(Reclaimed(node)) }
}

/// Looks up a keyed derived node; `probes` are its captures, `reads` the masks its layer gives. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_derived<K: NodeValue>(
    key: &KeyRef<'_>,
    shape: &Policies,
    deps: &[NodeHandle],
    probes: &[&dyn KeyedChangeDetector],
    reads: Option<&[SubNodeSet]>,
) -> Reclaim<K> {
    let parent_ids: smallvec::SmallVec<[NodeId; 4]> = parent_ids(deps);
    // What the dependencies read of each parent, or the masks a crate's layer gives (spec §7.6, Access).
    let masks: ReadMasks<'_> = read_masks(&parent_ids, deps, reads);
    reclaim_or_create(key, Kind::Derived, shape, &parent_ids, &masks, probes)
}

/// Looks up a keyed async source block; `probes` are its captures. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_source_async<K: NodeValue>(
    key: &KeyRef<'_>,
    shape: &Policies,
    probes: &[&dyn KeyedChangeDetector],
) -> Reclaim<K> {
    reclaim_or_create(key, Kind::AsyncSource, shape, &[], &ReadMasks::new(), probes)
}

/// Looks up a keyed source node; `probe` is its new value. Called by `node!`.
#[doc(hidden)]
pub fn reclaim_source<K: NodeValue>(key: &KeyRef<'_>, shape: &Policies, probe: &dyn KeyedChangeDetector) -> Reclaim<K> {
    reclaim_or_create(key, Kind::Source, shape, &[], &ReadMasks::new(), &[probe])
}
