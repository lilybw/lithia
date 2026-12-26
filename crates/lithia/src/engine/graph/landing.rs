// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Landing a value: how an emitted or written value compares with the one it would replace, and the change's stamp and
//! sub-nodes once it has replaced it (spec §6.1, §6.4, §7.6).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::options::Equals;
use crate::engine::context::ClosureGuard;
use crate::engine::graph::async_block::{AsyncBlock, BlockAndComparator, CurrentBlock};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::AnyNode;
use crate::engine::graph::parts::ReplacedCode;
use crate::engine::sync::{ArcCell, MutexGuard};
use crate::engine::value_cell::ValueCell;
use crate::{NodeValue, Ref};

/// Whose value a commit lands: a source write, which is a run of its own, or an item of a run.
pub(crate) enum CommitOrigin<'a, K: NodeValue> {
    /// A write to a source node with this block, if a block feeds it, whose place the write takes.
    Write(Option<&'a AsyncBlock<K>>),
    Item,
}

/// Values a commit displaced, dropped once the write lock is released.
pub(crate) struct Displaced<K: NodeValue> {
    /// A value `equals` or a superseded run discarded, or the old value a commit replaced in place.
    pub(crate) discarded: Option<K>,
    pub(crate) previous: Option<Arc<K>>,
    /// The block of an async source a write took the place of, which never runs if it had not started (spec §7.3
    /// item 5).
    pub(crate) overtaken_block: CurrentBlock<K>,
    /// The loads the write dropped: its node's own, and with a block those of the block for its outputs.
    pub(crate) dropped_loads: DroppedLoads,
}

impl<K: NodeValue> Default for Displaced<K> {
    fn default() -> Displaced<K> {
        Displaced {
            discarded: None,
            previous: None,
            overtaken_block: CurrentBlock::default(),
            dropped_loads: DroppedLoads::default(),
        }
    }
}

impl<K: NodeValue> Displaced<K> {
    /// Drops what the commit displaced off the protocol (spec §10.3).
    pub(crate) fn release(self, runtime: Option<&Handle>) {
        if let Some(value) = self.discarded {
            crate::engine::lifetime::drops::drop_owned(value, runtime);
        }
        if let Some(old) = self.previous {
            crate::engine::lifetime::drops::drop_value(old, runtime);
        }
        if let Some(code) = self.overtaken_block.stop() {
            crate::engine::lifetime::drops::drop_later(code, runtime);
        }
        self.dropped_loads.wake();
    }
}

/// What an emit of a node's own value displaced, of any value type; called to drop it once the write lock is released.
pub(crate) type DisplacedOwn = Box<dyn FnOnce(Option<&Handle>)>;

/// The comparator a run took as it started, an `Option<Equals<K>>`, for the emits of a node of any value type `K`.
pub(crate) type RunComparator = std::rc::Rc<dyn std::any::Any>;

/// Largest value replaced inside its `Arc`: two moves of 1 KiB under the cell's lock cost about what a new
/// `Arc` costs outside it, and cover a store of 62 `u64` fields (spec §6.1, §11.4 step 1).
const IN_PLACE_LIMIT: usize = 1024;

/// Takes a change's stamp and makes it the version of the node and the stamp of each of its values `changed` lists;
/// called with the value cell's lock held, so no reader sees the new value before its stamp (spec §11.4 step 5).
#[inline]
pub(crate) fn stamp_version(node: &dyn AnyNode, changed: &[SubNode]) -> Stamp {
    let stamp: Stamp = crate::engine::graph::ids::next_stamp();
    debug_assert!(stamp > node.visible_state().version.load(Ordering::Relaxed), "lithia: a node's version went back");
    // A sub-node's change stamp lands before the node's, which releases read after it (spec §7.6).
    for sub_node in changed {
        node.stamp_value(*sub_node, stamp);
    }
    // Readers load it with at least acquire ordering.
    node.visible_state().version.store(stamp, Ordering::Release);
    stamp
}

/// How a value compares with the one it would replace: whether they are equal, the parts in which they differ, and
/// whether a reader shares the current one, which is then not replaced in place (spec §6.1, §6.4, §7.6).
pub(crate) struct Comparison {
    equal: bool,
    shared: bool,
    parts: SubNodeSet,
}

/// Compares `next` with `cell`'s value, `held` if loaded, by `equals`; without a comparator they always differ
/// (spec §6.4).
pub(crate) fn compare<K: NodeValue>(
    node: &dyn AnyNode,
    cell: &ValueCell<K>,
    held: Option<Ref<K>>,
    next: &K,
    equals: Option<&Equals<K>>,
) -> Comparison {
    let Some(equals) = equals else {
        drop(held);
        return Comparison { equal: false, shared: false, parts: node.visible_state().every_part() };
    };
    // Compared on a clone, as the value cell's lock is held only for a clone, or a swap and its
    // stamp (spec §11.4 step 1); the clone goes before the value is replaced, which may then reuse its `Arc`.
    let Some(current) = held.or_else(|| cell.load()) else {
        return Comparison { equal: false, shared: true, parts: node.visible_state().every_part() };
    };
    let _guard: ClosureGuard = ClosureGuard::enter();
    // A node with parts learns which changed, and a value is equal when none did (spec §7.6).
    let differs: Option<SubNodeSet> = equals.differs(&current, next);
    // Held by the cell and this clone, unless a reader shares it.
    Comparison {
        equal: differs.is_none(),
        shared: Ref::is_held_by_another_reader(&current),
        parts: differs.unwrap_or_default(),
    }
}

/// Lands `next`, compared with `cell`'s value as `comparison` says, under the write lock; runs no user code. The stamp
/// it took and the parts it changed, if it differs; its caller wakes the value's streams once its locks are released
/// (`notify_changes`) (spec §6.1, §6.4, §7.6).
pub(crate) fn land<K: NodeValue>(
    node: &dyn AnyNode,
    cell: &ValueCell<K>,
    next: K,
    Comparison { equal, shared, parts }: Comparison,
    commit: CommitOrigin<'_, K>,
    displaced: &mut Displaced<K>,
) -> Option<(Stamp, SubNodeSet)> {
    // A write or an item is a success, equal or not: it ends `Pending`, clears the error, and drops the load of the write
    // before it (spec §3.4, §3.6).
    let succeed = |displaced: &mut Displaced<K>| {
        displaced.dropped_loads.add(node.visible_state().value_is_there());
    };
    match commit {
        CommitOrigin::Write(Some(block)) => replace_block(node, block, displaced, succeed),
        CommitOrigin::Write(None) | CommitOrigin::Item => succeed(displaced),
    }
    if equal {
        displaced.discarded = Some(next);
        return None;
    }
    // A host-node's own value has a change stamp of its own, its outputs the others; a node a crate gives parts changes
    // its own value and the parts its diff names (spec §7.6).
    let mut changed: smallvec::SmallVec<[SubNode; 2]> = smallvec::smallvec![SubNode::NODE];
    if !node.has_outputs() {
        changed.extend(parts.iter());
    }
    let stamp: Stamp = replace(cell, next, shared, displaced, || stamp_version(node, &changed));
    Some((stamp, parts))
}

/// Puts no block in the place of `block`, `node`'s, for a write from outside, and calls `succeed` in one step beside a
/// start: a block that started before entered the `Pending` the write ends, one after finds no block, or the next
/// refresh's, whose `Pending` this leaves. What the block still awaited goes, and one under way the writer stops once the
/// write has landed (spec §3.7 rule 4, §7.3 item 5, §8).
pub(crate) fn replace_block<K: NodeValue>(
    node: &dyn AnyNode,
    block: &AsyncBlock<K>,
    displaced: &mut Displaced<K>,
    succeed: impl FnOnce(&mut Displaced<K>),
) {
    let mut in_place: MutexGuard<'_, BlockAndComparator<K>> = block.lock();
    displaced.overtaken_block = in_place.replace(&node.scheduling().current_run, CurrentBlock::default());
    node.outputs_lose_their_body(&mut displaced.dropped_loads);
    succeed(displaced);
}

/// Stores `next` as the value, in place when no reader holds the current `Arc` and the old value
/// drops inline (spec §10.3), and calls `stamp` before the cell's lock is released (§11.4 step 5).
// Inlined into `land`, its one caller, so the stamp's closure costs no call.
#[inline(always)]
fn replace<K: NodeValue>(
    value: &ValueCell<K>,
    next: K,
    shared: bool,
    displaced: &mut Displaced<K>,
    stamp: impl Fn() -> Stamp,
) -> Stamp {
    let cell: &ArcCell<K> = match value {
        ValueCell::Shared(cell) => cell,
        // No reader holds a word: it is stored in place, and readers wait for its stamp (spec §11.4 step 5).
        ValueCell::Word(cell) => return cell.store_then(Some(crate::engine::value_cell::to_bits(&next)), &stamp),
    };
    // A value without drop glue is overwritten: one move, and nothing of the old one to drop.
    let next: K = if !shared && std::mem::size_of::<K>() <= IN_PLACE_LIMIT && !std::mem::needs_drop::<K>() {
        match cell.overwrite_unique_then(next, &stamp) {
            Ok(taken) => return taken,
            Err(next) => next,
        }
    } else {
        next
    };
    let next: K =
        if !shared && std::mem::size_of::<K>() <= IN_PLACE_LIMIT && crate::engine::lifetime::drops::drops_inline::<K>()
        {
            match cell.replace_unique_then(next, &stamp) {
                Ok((old, taken)) => {
                    displaced.discarded = Some(old);
                    return taken;
                }
                Err(next) => next,
            }
        } else {
            next
        };
    // Allocated before the lock is taken; the old value drops after it is released.
    let (previous, taken): (Option<Arc<K>>, Stamp) = cell.swap_then(Some(Arc::new(next)), &stamp);
    displaced.previous = previous;
    taken
}
