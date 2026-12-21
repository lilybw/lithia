// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's subscribers: its children by id, held weakly, each with the sub-nodes it reads (spec §7.5, §7.6).

use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{Children, WeakNodeRef};
use crate::engine::graph::sched::Sched;

/// A node's subscribers by id, held weakly and kept in id order in one list, which a release walks
/// densely. A removal marks its entry; marks are dropped at once when they reach half the list.
pub(crate) struct Subscribers {
    /// In id order; `None` marks a removed subscriber.
    pub(super) list: smallvec::SmallVec<[(NodeId, Option<Subscriber>); 2]>,
    /// How many entries are marked removed.
    pub(super) removed: usize,
}

/// A subscriber, and the sub-nodes it reads of this node: every one unless it reads only some (spec §7.6).
pub(crate) struct Subscriber {
    pub(crate) child: WeakNodeRef,
    pub(crate) reads: SubNodeSet,
}

impl Subscribers {
    pub(crate) const fn new() -> Subscribers {
        Subscribers { list: smallvec::SmallVec::new_const(), removed: 0 }
    }

    pub(crate) fn insert(&mut self, id: NodeId, child: WeakNodeRef, reads: SubNodeSet) {
        let child: Subscriber = Subscriber { child, reads };
        // Children are linked as they are created, so ids mostly arrive in order and go last.
        if self.list.last().is_none_or(|(last, _): &(NodeId, Option<Subscriber>)| *last < id) {
            self.list.push((id, Some(child)));
            return;
        }
        match self.list.binary_search_by_key(&id, |(known, _): &(NodeId, Option<Subscriber>)| *known) {
            Ok(at) => {
                if self.list[at].1.replace(child).is_none() {
                    self.removed -= 1;
                }
            }
            Err(at) => self.list.insert(at, (id, Some(child))),
        }
    }

    /// Removes `id`; true if it was there.
    pub(crate) fn remove(&mut self, id: NodeId) -> bool {
        let Ok(at) = self.list.binary_search_by_key(&id, |(known, _): &(NodeId, Option<Subscriber>)| *known) else {
            return false;
        };
        if self.list[at].1.take().is_none() {
            return false;
        }
        self.removed += 1;
        if self.removed * 2 >= self.list.len() {
            self.compact();
        }
        true
    }

    /// Drops the marked entries.
    fn compact(&mut self) {
        self.keep(|entry: &mut Option<Subscriber>| -> bool { entry.is_some() });
    }

    /// Keeps the entries `f` accepts, in order, in one pass over the list; `f` must drop every marked one.
    #[inline(always)]
    fn keep(&mut self, mut f: impl FnMut(&mut Option<Subscriber>) -> bool) {
        let entries: &mut [(NodeId, Option<Subscriber>)] = self.list.as_mut_slice();
        let mut kept: usize = 0;
        for at in 0..entries.len() {
            if f(&mut entries[at].1) {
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

    /// How many subscribers are held: freed ones not yet pruned included, removed ones not.
    pub(crate) fn len(&self) -> usize {
        self.list.len() - self.removed
    }

    /// The live subscribers in id order; freed and removed ones are pruned in the same walk.
    pub(crate) fn live(&mut self) -> Children {
        // Sized once: a list of more than two children allocates once instead of doubling; one that
        // fits inline skips the reserve call.
        let mut out: Children = Children::new();
        let count: usize = self.len();
        if count > out.inline_size() {
            out.reserve_exact(count);
        }
        self.keep(|entry: &mut Option<Subscriber>| -> bool {
            match entry.as_ref().and_then(|subscriber: &Subscriber| subscriber.child.upgrade()) {
                Some(node) => {
                    out.push(node);
                    true
                }
                None => false,
            }
        });
        out
    }

    /// The live subscribers in id order that read any of `changed`, tested before they are upgraded;
    /// freed ones among them and removed ones are pruned (spec §7.6). Sized once from a count of the readers.
    pub(crate) fn reading(&mut self, changed: SubNodeSet) -> Children {
        let mut out: Children = Children::new();
        // Counting is a mask test per entry, cheaper than the doublings a wide fan-out would make.
        let count: usize = self
            .list
            .iter()
            .filter(|(_, entry): &&(NodeId, Option<Subscriber>)| {
                entry.as_ref().is_some_and(|subscriber: &Subscriber| !subscriber.reads.intersection(changed).is_empty())
            })
            .count();
        if count > out.inline_size() {
            out.reserve_exact(count);
        }
        self.keep(|entry: &mut Option<Subscriber>| -> bool {
            let Some(subscriber) = entry else {
                return false;
            };
            if subscriber.reads.intersection(changed).is_empty() {
                return true;
            }
            match subscriber.child.upgrade() {
                Some(node) => {
                    out.push(node);
                    true
                }
                None => false,
            }
        });
        out
    }
}

impl Sched {
    /// The live subscribers in id order, the order ties break in (spec §7.5), pruning freed ones;
    /// the caller drops them after unlocking.
    pub(crate) fn children(&mut self) -> Children {
        self.subscribers.live()
    }

    /// The live subscribers reading any of `changed`, as `children` gathers them (spec §7.6).
    pub(crate) fn children_reading(&mut self, changed: SubNodeSet) -> Children {
        if changed == SubNodeSet::ALL { self.subscribers.live() } else { self.subscribers.reading(changed) }
    }

    /// Whether any node subscribes to this one.
    pub(crate) fn has_subscribers(&self) -> bool {
        !self.subscribers.is_empty()
    }
}
