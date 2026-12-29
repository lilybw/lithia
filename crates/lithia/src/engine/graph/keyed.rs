// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed nodes in the graph: their keys and kept inputs, their creator's sets of them, and what a creation reads of its
//! parents, which a reclaimed node must read alike (spec §7.6, §10.1, Keyed nodes).

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::Site;
use crate::access::sub_nodes::SubNode;
use crate::api::handle::NodeHandle;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::AnyValue;
use crate::engine::graph::parts::Edge;
use crate::engine::graph::scheduling::SchedulingState;

/// A key's hash, mixed with its site's address; equal keys at one site hash alike.
pub(crate) type KeyHash = u64;
/// Keyed nodes whose keys share one hash.
type Bucket = Vec<NodeRef>;
/// A captured input kept for comparison with a later creation's, its type erased.
#[doc(hidden)]
pub trait ComparedInput: Send + Sync {
    fn as_any(&self) -> &(dyn Any + Send + Sync);
    /// Whether `other` is an equal input; runs its type's `PartialEq`.
    fn same(&self, other: &dyn ComparedInput) -> bool;
}

impl<T: PartialEq + Send + Sync + 'static> ComparedInput for T {
    fn as_any(&self) -> &(dyn Any + Send + Sync) {
        self
    }

    fn same(&self, other: &dyn ComparedInput) -> bool {
        other.as_any().downcast_ref::<T>() == Some(self)
    }
}

/// A captured input as it is kept.
pub(crate) type StoredInput = Box<dyn ComparedInput>;

/// A key with its type erased.
pub(crate) trait DynKey: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn same(&self, other: &dyn DynKey) -> bool;
    fn hash_at(&self, site: &'static Site) -> KeyHash;
}

impl<T: Hash + Eq + Send + Sync + 'static> DynKey for T {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn same(&self, other: &dyn DynKey) -> bool {
        other.as_any().downcast_ref::<T>() == Some(self)
    }

    fn hash_at(&self, site: &'static Site) -> KeyHash {
        key_hash(site, self)
    }
}

/// Hashes a key together with its site and type, so keys of different sites never meet.
fn key_hash<T: Hash + 'static>(site: &'static Site, value: &T) -> KeyHash {
    let mut hasher: DefaultHasher = DefaultHasher::new();
    std::ptr::from_ref(site).addr().hash(&mut hasher);
    TypeId::of::<T>().hash(&mut hasher);
    value.hash(&mut hasher);
    hasher.finish()
}

/// A key looked up before anything is created: its site, its hash there, and its value, borrowed.
#[derive(Clone, Copy)]
pub(crate) struct KeyDetector<'a> {
    pub(crate) site: &'static Site,
    pub(crate) hash: KeyHash,
    pub(crate) value: &'a dyn DynKey,
}

/// A node's key, kept in its record.
pub(crate) struct Key {
    pub(crate) hash: KeyHash,
    value: Arc<dyn DynKey>,
}

impl Key {
    /// The key `value` takes at `site`.
    pub(crate) fn new(value: Arc<dyn DynKey>, site: &'static Site) -> Key {
        Key { hash: value.hash_at(site), value }
    }

    /// Whether this key is the one hashed to `hash` with value `value`; runs the key type's `PartialEq`.
    pub(crate) fn matches(&self, hash: KeyHash, value: &dyn DynKey) -> bool {
        self.hash == hash && self.value.same(value)
    }

    /// The key's value, shared with the lineage it names.
    pub(crate) fn share(&self) -> SharedKey {
        SharedKey(Some(self.value.clone()))
    }
}

/// A key value a lineage keeps; dropped off the protocol, like the node's own key.
pub(crate) struct SharedKey(Option<Arc<dyn DynKey>>);

impl SharedKey {
    /// Whether `key` has this value; runs the key type's `PartialEq`, so never under a lock.
    pub(crate) fn same(&self, key: &Key) -> bool {
        self.0.as_ref().is_some_and(|own: &Arc<dyn DynKey>| own.same(&*key.value))
    }
}

impl Drop for SharedKey {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            crate::engine::lifetime::drops::drop_later(value, None);
        }
    }
}

/// One captured value, compared against what a reclaimed node stored (spec §4.7).
#[doc(hidden)]
pub trait KeyedChangeDetector {
    /// Whether `stored` holds an equal input.
    fn matches(&self, stored: &(dyn Any + Send + Sync)) -> bool;
    /// What to compare later runs against; `None` when the value cannot be compared.
    fn keep(&self) -> Option<StoredInput>;
}

/// The inputs a keyed node, or one of its loads, was last made of; a clone shares them, for a comparison with no lock
/// held.
#[doc(hidden)]
#[derive(Clone)]
pub struct CapturedComparisonInputs(Arc<Vec<Option<StoredInput>>>);

impl CapturedComparisonInputs {
    /// Keeps a copy of each change detector's value. `CapturedComparisonInputs::of(&[&__lithia_p0])`
    pub fn of(probes: &[&dyn KeyedChangeDetector]) -> CapturedComparisonInputs {
        CapturedComparisonInputs(Arc::new(probes.iter().map(|probe: &&dyn KeyedChangeDetector| probe.keep()).collect()))
    }

    /// Inputs that nothing equals, for a load of which it isn't known what it is made of.
    /// `CapturedComparisonInputs::equal_to_none()`
    pub fn equal_to_none() -> CapturedComparisonInputs {
        CapturedComparisonInputs(Arc::new(vec![None]))
    }

    /// Drops the kept copies off the protocol, if no clone is left; with nothing kept, no user code can run and it drops
    /// here.
    pub(crate) fn release(self, runtime: Option<&tokio::runtime::Handle>) {
        if let Some(kept) = Arc::into_inner(self.0)
            && !kept.is_empty()
        {
            crate::engine::lifetime::drops::drop_later(kept, runtime);
        }
    }

    /// Whether every change detector matches what was kept.
    pub(crate) fn matches(&self, probes: &[&dyn KeyedChangeDetector]) -> bool {
        self.0.len() == probes.len()
            && self.0.iter().zip(probes).all(|(stored, probe): (&Option<StoredInput>, &&dyn KeyedChangeDetector)| {
                stored.as_deref().is_some_and(|stored: &dyn ComparedInput| probe.matches(stored.as_any()))
            })
    }

    /// Whether `later` holds equal inputs; one that cannot be compared equals none.
    pub(crate) fn same(&self, later: &CapturedComparisonInputs) -> bool {
        self.0.len() == later.0.len()
            && self.0.iter().zip(&*later.0).all(|kept: (&Option<StoredInput>, &Option<StoredInput>)| match kept {
                (Some(stored), Some(later)) => stored.same(&**later),
                _ => false,
            })
    }
}

/// What the maker of a keyed source node gave one of its values last, which its next run's is compared with, so that a
/// write from outside stays until the maker gives another (spec §4.7, §10.1, Keyed nodes).
#[derive(Default)]
pub(crate) enum LastGiven {
    /// Nothing yet.
    #[default]
    Nothing,
    /// A `Ref` of the value.
    Value(AnyValue),
    /// A load, by what the expression that gave it is made of: no two loads can be compared.
    Load(CapturedComparisonInputs),
}

/// A load that a maker gives, by the output it is for, none for the node's own value, and what it is made of.
pub(crate) type LoadGiven = (Option<u32>, CapturedComparisonInputs);

/// What a keyed source node's maker gave its own value last, then each output; empty for a node its body alone writes.
#[derive(Default)]
pub(crate) struct LastGivenValues(Vec<LastGiven>);

impl LastGivenValues {
    /// The value `output`, or the own value, was given, unless that was a load; shared, for a comparison with no lock
    /// held.
    pub(crate) fn value(&self, output: Option<u32>) -> Option<AnyValue> {
        match self.0.get(LastGivenValues::place_of(output))? {
            LastGiven::Value(value) => Some(value.clone()),
            LastGiven::Nothing | LastGiven::Load(_) => None,
        }
    }

    /// What the load `output`, or the own value, was given is made of, unless that was a value; shared alike.
    pub(crate) fn load(&self, output: Option<u32>) -> Option<CapturedComparisonInputs> {
        match self.0.get(LastGivenValues::place_of(output))? {
            LastGiven::Load(made_of) => Some(made_of.clone()),
            LastGiven::Nothing | LastGiven::Value(_) => None,
        }
    }

    /// Notes what `output`, or the own value, is given; returns what it was given before.
    pub(crate) fn note(&mut self, output: Option<u32>, given: LastGiven) -> LastGiven {
        let place: usize = LastGivenValues::place_of(output);
        if self.0.len() <= place {
            self.0.resize_with(place + 1, LastGiven::default);
        }
        std::mem::replace(&mut self.0[place], given)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn place_of(output: Option<u32>) -> usize {
        output.map_or(0, |index: u32| index as usize + 1)
    }
}

/// Keyed nodes of one creator, by key hash, each list in creation order.
#[derive(Default)]
pub(crate) struct KeyedSet(BTreeMap<KeyHash, Bucket>);

impl KeyedSet {
    pub(crate) fn insert(&mut self, node: NodeRef) {
        let hash: KeyHash = node.key().map_or(0, |key: &Key| key.hash);
        self.0.entry(hash).or_default().push(node);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &NodeRef> {
        self.0.values().flatten()
    }

    /// Moves every node of `other` in, after this set's own.
    pub(crate) fn merge(&mut self, other: KeyedSet) {
        if other.is_empty() {
            return;
        }
        for (hash, mut list) in other.0 {
            self.0.entry(hash).or_default().append(&mut list);
        }
    }

    pub(crate) fn drain_into(&mut self, out: &mut Vec<NodeRef>) {
        if self.is_empty() {
            return;
        }
        for (_, list) in std::mem::take(&mut self.0) {
            out.extend(list);
        }
    }

    pub(crate) fn remove(&mut self, id: NodeId) -> Option<NodeRef> {
        let mut found: Option<(KeyHash, usize)> = None;
        for (hash, list) in &self.0 {
            if let Some(at) = list.iter().position(|node: &NodeRef| node.identity().id == id) {
                found = Some((*hash, at));
                break;
            }
        }
        let (hash, at): (KeyHash, usize) = found?;
        let list: &mut Vec<NodeRef> = self.0.get_mut(&hash)?;
        let node: NodeRef = list.remove(at);
        if list.is_empty() {
            self.0.remove(&hash);
        }
        Some(node)
    }

    /// The nodes whose key hashes to `hash` and that `fits`, in creation order; compares no keys.
    pub(crate) fn bucket(&self, hash: KeyHash, fits: impl Fn(&dyn AnyNode) -> bool) -> Vec<NodeRef> {
        self.0.get(&hash).map_or_else(Vec::new, |list: &Vec<NodeRef>| {
            list.iter().filter(|node: &&NodeRef| fits(node.as_node())).cloned().collect()
        })
    }

    /// Takes node `id` from the nodes whose key hashes to `hash`.
    pub(crate) fn take(&mut self, hash: KeyHash, id: NodeId) -> Option<NodeRef> {
        let list: &mut Vec<NodeRef> = self.0.get_mut(&hash)?;
        let at: usize = list.iter().position(|node: &NodeRef| node.identity().id == id)?;
        let node: NodeRef = list.remove(at);
        if list.is_empty() {
            self.0.remove(&hash);
        }
        Some(node)
    }
}

/// Whether `node`'s key is the one hashed to `hash` with value `value`; runs the key type's `PartialEq`, so never
/// under a lock.
pub(crate) fn has_key(node: &NodeRef, hash: KeyHash, value: &dyn DynKey) -> bool {
    node.key().is_some_and(|own: &Key| own.matches(hash, value))
}

/// Adds a fresh keyed node to its creator's set; returns the nodes there already whose key hashes
/// alike, for [`is_duplicate`] once the lock is released.
pub(crate) fn note_fresh(creator: &mut SchedulingState, node: &NodeRef) -> Vec<NodeRef> {
    let hash: KeyHash = node.key().map_or(0, |key: &Key| key.hash);
    let keyed: &mut KeyedSet = &mut creator.creations_mut().keyed_nodes;
    let alike: Vec<NodeRef> = keyed.bucket(hash, |_: &dyn AnyNode| true);
    keyed.insert(node.clone());
    alike
}

/// Whether one of `alike` has `node`'s key: a run created it twice; reported, never refused.
pub(crate) fn is_duplicate(node: &NodeRef, alike: &[NodeRef]) -> bool {
    let Some(key) = node.key() else {
        return false;
    };
    alike.iter().any(|other: &NodeRef| has_key(other, key.hash, &*key.value))
}

/// A creation's edges, sorted; four inline.
pub(crate) type Edges = smallvec::SmallVec<[Edge; 4]>;

/// The edges `deps` make, each a parent and the sub-node read of it, sorted and distinct, or those `given` names, a
/// list per dependency (spec §7.6); node creation and a keyed lookup both use it (spec §10.1, Keyed nodes).
pub(crate) fn edges_of(deps: &[NodeHandle], given: Option<&[Vec<SubNode>]>) -> Edges {
    // A dependency reads its parent's own value, an output's if it names one, its state or its error: each is an edge
    // of its own, and two dependencies on one sub-node are one edge. A crate's lists name what each dependency reads;
    // a part they name that the parent lacks is its own value, as is a list naming nothing.
    if let Some(lists) = given {
        assert_eq!(lists.len(), deps.len(), "lithia: one list of sub-nodes per dependency");
    }
    let mut edges: Edges = Edges::new();
    for (at, dep) in deps.iter().enumerate() {
        let parent: NodeId = dep.node.identity().id;
        match given {
            Some(lists) if !lists[at].is_empty() => {
                edges.extend(lists[at].iter().map(|sub_node: &SubNode| Edge {
                    parent,
                    sub_node: sub_node_the_parent_has(dep.node.as_node(), *sub_node),
                }));
            }
            Some(_) => edges.push(Edge { parent, sub_node: SubNode::NODE }),
            None => {
                edges.push(Edge { parent, sub_node: dep.sub_node() });
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// `sub_node` as `node` has it: a part it lacks is its own value.
fn sub_node_the_parent_has(node: &dyn AnyNode, sub_node: SubNode) -> SubNode {
    let parts: u32 = match node.outputs() {
        [] => u32::from(node.visible_state().stamps.parts()),
        outputs => u32::try_from(outputs.len()).unwrap_or(u32::MAX),
    };
    match sub_node.part_index() {
        Some(index) if index >= parts => SubNode::NODE,
        _ => sub_node,
    }
}

/// Whether a reclaimed node's body may write the same nodes, `captured`, as the new creation's would.
pub(crate) fn same_targets(node: &dyn AnyNode, captured: &[NodeRef]) -> bool {
    let mut wanted: Vec<NodeId> = captured.iter().map(|target: &NodeRef| target.identity().id).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let mut held: Vec<NodeId> = node
        .write_targets()
        .iter()
        .filter_map(WeakNodeRef::upgrade)
        .map(|target: NodeRef| target.identity().id)
        .collect();
    held.sort_unstable();
    held.dedup();
    wanted == held
}
