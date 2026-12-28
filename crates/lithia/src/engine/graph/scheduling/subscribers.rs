// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's subscribers: the edges its children have to its sub-nodes, each child held weakly (spec §7.5, §7.6).

use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{Children, NodeRef, Readers, WeakNodeRef};
use crate::engine::graph::scheduling::SchedulingState;
use crate::engine::graph::sub_nodes::SubNodesChanged;

/// The subscribers of a node's sub-nodes, one entry per edge, in child id order in one list a release walks densely;
/// a removal marks its entries, dropped once marks reach half the list.
pub(crate) struct Subscribers {
    /// In order of child id, then sub-node; `None` marks a removed edge.
    pub(super) list: smallvec::SmallVec<[(Subscription, Option<WeakNodeRef>); 2]>,
    /// How many entries are marked removed.
    pub(super) removed: usize,
}

/// What one entry names: the child, and the sub-node of this node it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Subscription {
    pub(crate) child: NodeId,
    pub(crate) sub_node: SubNode,
}

impl Subscribers {
    pub(crate) const fn new() -> Subscribers {
        Subscribers { list: smallvec::SmallVec::new_const(), removed: 0 }
    }

    /// Adds `child`'s edge to the sub-node `sub_node`.
    pub(crate) fn insert(&mut self, id: NodeId, sub_node: SubNode, child: WeakNodeRef) {
        let key: Subscription = Subscription { child: id, sub_node };
        // Children are linked as they are created, so ids mostly arrive in order and go last.
        if self.list.last().is_none_or(|(last, _): &(Subscription, Option<WeakNodeRef>)| *last < key) {
            self.list.push((key, Some(child)));
            return;
        }
        match self.list.binary_search_by_key(&key, |(known, _): &(Subscription, Option<WeakNodeRef>)| *known) {
            Ok(at) => {
                if self.list[at].1.replace(child).is_none() {
                    self.removed -= 1;
                }
            }
            Err(at) => self.list.insert(at, (key, Some(child))),
        }
    }

    /// Removes every edge of the child `id`; true if it had one.
    pub(crate) fn remove(&mut self, id: NodeId) -> bool {
        let first: usize =
            self.list.partition_point(|(known, _): &(Subscription, Option<WeakNodeRef>)| known.child < id);
        let mut found: bool = false;
        for (known, entry) in self.list[first..].iter_mut() {
            if known.child != id {
                break;
            }
            if entry.take().is_some() {
                found = true;
                self.removed += 1;
            }
        }
        if self.removed * 2 >= self.list.len() {
            self.compact();
        }
        found
    }

    /// Drops the marked entries.
    fn compact(&mut self) {
        self.keep(|_: Subscription, entry: &mut Option<WeakNodeRef>| -> bool { entry.is_some() });
    }

    /// Keeps the entries `f` accepts, in order, in one pass over the list; `f` must drop every marked one.
    #[inline(always)]
    fn keep(&mut self, mut f: impl FnMut(Subscription, &mut Option<WeakNodeRef>) -> bool) {
        let entries: &mut [(Subscription, Option<WeakNodeRef>)] = self.list.as_mut_slice();
        let mut kept: usize = 0;
        for at in 0..entries.len() {
            let key: Subscription = entries[at].0;
            if f(key, &mut entries[at].1) {
                if kept != at {
                    entries.swap(kept, at);
                }
                kept += 1;
            }
        }
        self.list.truncate(kept);
        self.removed = 0;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.len() == self.removed
    }

    pub(crate) fn clear(&mut self) {
        *self = Subscribers::new();
    }

    /// How many edges are held: those of freed children not yet pruned included, removed ones not.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.list.len() - self.removed
    }

    /// The live children in id order, once each; freed and removed ones are pruned in the same walk.
    pub(crate) fn live(&mut self) -> Children {
        // Sized once: a list of more than two children allocates once instead of doubling; one that
        // fits inline skips the reserve call.
        let mut out: Children = Children::new();
        let mut count: usize = 0;
        let mut last: Option<NodeId> = None;
        for (key, entry) in &self.list {
            if entry.is_some() && last != Some(key.child) {
                count += 1;
                last = Some(key.child);
            }
        }
        if count > out.inline_size() {
            out.reserve_exact(count);
        }
        let mut upgraded: Option<NodeId> = None;
        self.keep(|key: Subscription, entry: &mut Option<WeakNodeRef>| -> bool {
            // A child's edges sit together: the first one upgraded stands for the rest.
            if upgraded == Some(key.child) {
                return entry.is_some();
            }
            match entry.as_ref().and_then(std::sync::Weak::upgrade) {
                Some(node) => {
                    out.push(node);
                    upgraded = Some(key.child);
                    true
                }
                None => false,
            }
        });
        out
    }

    /// The live edges to a sub-node `changed` names, in child id order, each with its child; freed and removed ones
    /// are pruned (spec §7.6). Sized once from a count of them.
    pub(crate) fn reading(&mut self, changed: &SubNodesChanged) -> Readers {
        let mut out: Readers = Readers::new();
        // Counting is a test per entry, cheaper than the doublings a wide fan-out would make.
        let count: usize = self
            .list
            .iter()
            .filter(|(key, entry): &&(Subscription, Option<WeakNodeRef>)| {
                entry.is_some() && changed.contains(key.sub_node)
            })
            .count();
        if count > out.inline_size() {
            out.reserve_exact(count);
        }
        let mut upgraded: Option<NodeId> = None;
        self.keep(|key: Subscription, entry: &mut Option<WeakNodeRef>| -> bool {
            let Some(child) = entry else {
                return false;
            };
            if !changed.contains(key.sub_node) {
                return true;
            }
            // A child's edges sit together: one upgrade serves them all.
            let held: Option<NodeRef> = match (upgraded, out.last()) {
                (Some(id), Some((last, _))) if id == key.child => Some(last.clone()),
                _ => child.upgrade(),
            };
            match held {
                Some(node) => {
                    out.push((node, key.sub_node));
                    upgraded = Some(key.child);
                    true
                }
                None => false,
            }
        });
        out
    }
}

impl SchedulingState {
    /// The live children in id order, once each, the order ties break in (spec §7.5), pruning freed ones;
    /// the caller drops them after unlocking.
    pub(crate) fn children(&mut self) -> Children {
        self.subscribers.live()
    }

    /// The live edges to its sub-nodes that a change of `changed` reaches, in child id order (spec §7.6).
    pub(crate) fn readers(&mut self, changed: &SubNodesChanged) -> Readers {
        self.subscribers.reading(changed)
    }

    /// The live edges to its sub-nodes that `reads` picks, each as its reader.
    pub(crate) fn readers_where(&mut self, reads: impl Fn(SubNode) -> bool) -> Vec<NodeRef> {
        self.readers(&SubNodesChanged::Every)
            .into_iter()
            .filter(|(_, sub_node): &(NodeRef, SubNode)| reads(*sub_node))
            .map(|(reader, _): (NodeRef, SubNode)| reader)
            .collect()
    }

    /// Whether any node subscribes to this one.
    pub(crate) fn has_subscribers(&self) -> bool {
        !self.subscribers.is_empty()
    }
}
