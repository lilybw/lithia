// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed nodes in the graph: their keys and kept inputs, their creator's sets of them, and what a creation reads of its
//! parents, which a reclaimed node must read alike (spec §7.6, §10.1, Keyed nodes).

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::Site;
use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::handle::{NodeHandle, Part};
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::{own_value, sub_node_of};
use crate::engine::graph::sched::Sched;
use crate::engine::graph::sub_nodes::{Read, SubNodeRecord, SubNodeStamps, WHOLE};

/// A key's hash, mixed with its site's address; equal keys at one site hash alike.
pub(crate) type KeyHash = u64;
/// Keyed nodes whose keys share one hash.
type Bucket = Vec<NodeRef>;
/// A captured input kept for comparison with the next creation's, type-erased.
pub(crate) type StoredInput = Box<dyn Any + Send + Sync>;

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

/// A node's key, kept in its header.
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

/// The inputs a keyed node was last created with.
#[doc(hidden)]
pub struct Inputs(Vec<Option<StoredInput>>);

impl Inputs {
    /// Keeps a copy of each change detector's value. `Inputs::of(&[&__lithia_p0])`
    pub fn of(probes: &[&dyn KeyedChangeDetector]) -> Inputs {
        Inputs(probes.iter().map(|probe: &&dyn KeyedChangeDetector| probe.keep()).collect())
    }

    /// Drops the kept copies off the protocol; with nothing kept, no user code can run and it drops here.
    pub(crate) fn release(self, runtime: Option<&tokio::runtime::Handle>) {
        if !self.0.is_empty() {
            crate::engine::lifetime::drops::drop_later(self, runtime);
        }
    }

    /// Whether every change detector matches what was kept.
    pub(crate) fn matches(&self, probes: &[&dyn KeyedChangeDetector]) -> bool {
        self.0.len() == probes.len()
            && self.0.iter().zip(probes).all(|(stored, probe): (&Option<StoredInput>, &&dyn KeyedChangeDetector)| {
                stored.as_deref().is_some_and(|stored: &(dyn Any + Send + Sync)| probe.matches(stored))
            })
    }
}

/// Keyed nodes of one creator, by key hash, each list in creation order.
#[derive(Default)]
pub(crate) struct KeyedSet(BTreeMap<KeyHash, Bucket>);

impl KeyedSet {
    pub(crate) fn insert(&mut self, node: NodeRef) {
        let hash: KeyHash = node.header().key().map_or(0, |key: &Key| key.hash);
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
            if let Some(at) = list.iter().position(|node: &NodeRef| node.header().id == id) {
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
    pub(crate) fn bucket(&self, hash: KeyHash, fits: impl Fn(&Header) -> bool) -> Vec<NodeRef> {
        self.0.get(&hash).map_or_else(Vec::new, |list: &Vec<NodeRef>| {
            list.iter().filter(|node: &&NodeRef| fits(node.header())).cloned().collect()
        })
    }

    /// Takes node `id` from the nodes whose key hashes to `hash`.
    pub(crate) fn take(&mut self, hash: KeyHash, id: NodeId) -> Option<NodeRef> {
        let list: &mut Vec<NodeRef> = self.0.get_mut(&hash)?;
        let at: usize = list.iter().position(|node: &NodeRef| node.header().id == id)?;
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
    node.header().key().is_some_and(|own: &Key| own.matches(hash, value))
}

/// Adds a fresh keyed node to its creator's set; returns the nodes there already whose key hashes
/// alike, for [`is_duplicate`] once the lock is released.
pub(crate) fn note_fresh(creator: &mut Sched, node: &NodeRef) -> Vec<NodeRef> {
    let hash: KeyHash = node.header().key().map_or(0, |key: &Key| key.hash);
    let keyed: &mut KeyedSet = &mut creator.creations_mut().keyed;
    let alike: Vec<NodeRef> = keyed.bucket(hash, |_: &Header| true);
    keyed.insert(node.clone());
    alike
}

/// Whether one of `alike` has `node`'s key: a run created it twice; reported, never refused.
pub(crate) fn is_duplicate(node: &NodeRef, alike: &[NodeRef]) -> bool {
    let header: &Header = node.header();
    let Some(key) = header.key() else {
        return false;
    };
    alike.iter().any(|other: &NodeRef| has_key(other, key.hash, &*key.value))
}

/// One parent's read: the sub-nodes a creation reads of it, and that parent's stamps.
pub(crate) type ParentRead<'a> = Option<(SubNodeSet, &'a Arc<SubNodeStamps>)>;
/// What a creation reads of each parent, by parent index; four parents inline.
pub(crate) type ReadMasks<'a> = smallvec::SmallVec<[ParentRead<'a>; 4]>;

/// The ids of the nodes `deps` depend on, sorted and distinct: a new node's parents, by index.
pub(crate) fn parent_ids(deps: &[NodeHandle]) -> smallvec::SmallVec<[NodeId; 4]> {
    let mut ids: smallvec::SmallVec<[NodeId; 4]> = deps.iter().map(|dep: &NodeHandle| dep.0.header().id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The sub-nodes `deps` read of each parent in `parent_ids`, or those `given` names, one mask per dependency
/// (spec §7.6); node creation and a keyed lookup both use it (spec §10.1, Keyed nodes).
pub(crate) fn read_masks<'a>(
    parent_ids: &[NodeId],
    deps: &'a [NodeHandle],
    given: Option<&[SubNodeSet]>,
) -> ReadMasks<'a> {
    // Dependencies on one parent merge into its read. Every node has stamps, so a child keeps those of each parent and
    // filters each release on its own side. A dependency reads its parent's value, an output's if it names one, unless
    // it reads the parent's state or error: a state or error stabilized with a raised carry is no change to a reader of
    // values, and a change of value none to a reader of the state or the error (spec §3.4, §7.6, State and error
    // stamps). A crate's masks name what each dependency reads; any value they name of a parent without sub-nodes of
    // its own is its value.
    if let Some(masks) = given {
        assert_eq!(masks.len(), deps.len(), "lithia: one sub-node mask per dependency");
    }
    let mut reads: ReadMasks<'a> = smallvec::smallvec![None; parent_ids.len()];
    for (at, dep) in deps.iter().enumerate() {
        let header: &'a Header = dep.0.header();
        let Ok(index) = parent_ids.binary_search(&header.id) else { continue };
        let versions: &'a Arc<SubNodeStamps> = &header.stamps;
        let mask: SubNodeSet = match (given, dep.2, dep.1) {
            (Some(masks), _, _) => masks[at],
            (None, Part::State, _) => SubNode::STATE.into(),
            (None, Part::Error, _) => SubNode::ERROR.into(),
            (None, Part::Value, Some(output)) => sub_node_of(output),
            (None, Part::Value, None) if !header.outputs().is_empty() => own_value(),
            (None, Part::Value, None) => versions.all(),
        };
        let mask: SubNodeSet = if !versions.own() && !mask.intersection(SubNodeSet::VALUES).is_empty() {
            mask.union(versions.all())
        } else {
            mask
        };
        let read: &mut (SubNodeSet, &'a Arc<SubNodeStamps>) = reads[index].get_or_insert((SubNodeSet::EMPTY, versions));
        read.0 = read.0.union(mask.intersection(versions.all().union(SubNodeSet::STATE_AND_ERROR)));
    }
    // Every sub-node and neither the state nor the error stamp: a whole read, which tests the version alone.
    for (mask, versions) in reads.iter_mut().flatten() {
        if *mask == versions.all() {
            *mask = WHOLE;
        }
    }
    reads
}

/// Whether `header` reads of each of its parents what `masks` name: a node that would read other sub-nodes of one
/// is never reclaimed, as its parents' subscriber entries hold what it reads (spec §10.1, Keyed nodes).
pub(crate) fn same_reads(header: &Header, masks: &ReadMasks<'_>) -> bool {
    let reads: &[Option<Read>] = header.sub_nodes.as_deref().map_or(&[], |sub_nodes: &SubNodeRecord| &sub_nodes.reads);
    reads.len() == masks.len()
        && reads.iter().zip(masks).all(|(read, mask): (&Option<Read>, &ParentRead<'_>)| {
            read.as_ref().map(|read: &Read| read.mask) == mask.map(|(mask, _): (SubNodeSet, &Arc<SubNodeStamps>)| mask)
        })
}

/// Whether a reclaimed node's body may write the same nodes, `captured`, as the new creation's would.
pub(crate) fn same_targets(header: &Header, captured: &[NodeRef]) -> bool {
    let mut wanted: Vec<NodeId> = captured.iter().map(|node: &NodeRef| node.header().id).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let mut held: Vec<NodeId> =
        header.targets().iter().filter_map(WeakNodeRef::upgrade).map(|node: NodeRef| node.header().id).collect();
    held.sort_unstable();
    held.dedup();
    wanted == held
}
