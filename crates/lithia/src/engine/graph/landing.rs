// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Landing a value: how an emitted or written value compares with the one it would replace, and the change's stamp and
//! sub-nodes once it has replaced it (spec §6.1, §6.4, §7.6).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::access::sub_nodes::SubNode;
use crate::api::options::Equals;
use crate::engine::context::ClosureGuard;
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{AnyNode, BodyAndComparator, BodySlot};
use crate::engine::graph::outputs::{AnyOutput, DisplacedOutputs, Emit, Emits, EmitsThatDiffer, land_together};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::graph::visible_state::phase;
use crate::engine::run::control::RunControl;
use crate::engine::sync::{ArcCell, Mutex};
use crate::engine::value_cell::ValueCell;
use crate::{NodeValue, Ref};

/// Whose value a commit lands: a source write, which is a run of its own, or an item of a run.
pub(crate) enum CommitOrigin<'a, K: NodeValue> {
    /// A write to a node with this code, if it has a body: an async source, whose block the write overtakes.
    Write(Option<&'a Mutex<BodyAndComparator<K>>>),
    Item(&'a RunControl),
}

/// Values a commit displaced, dropped once the write lock is released.
pub(crate) struct Displaced<K: NodeValue> {
    /// A value `equals` or a superseded run discarded, or the old value a commit replaced in place.
    pub(crate) discarded: Option<K>,
    pub(crate) previous: Option<Arc<K>>,
    /// An async source block a write overtook before it started, which never runs (spec §7.3 item 5).
    pub(crate) overtaken_block: BodySlot<K>,
}

impl<K: NodeValue> Default for Displaced<K> {
    fn default() -> Displaced<K> {
        Displaced { discarded: None, previous: None, overtaken_block: None }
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
        if let Some(block) = self.overtaken_block {
            crate::engine::lifetime::drops::drop_later(block, runtime);
        }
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
/// called with the value cell's lock held, so no reader sees the new value before its stamp exists (spec §11.4 step 5).
#[inline]
pub(crate) fn stamp_version(node: &dyn AnyNode, changed: &[SubNode]) -> Stamp {
    let shared_node: crate::engine::graph::node::SharedDomains<'_> = node.shared_domains();
    let stamp: Stamp = crate::engine::graph::ids::next_stamp();
    debug_assert!(
        stamp > shared_node.visible_state.version.load(Ordering::Relaxed),
        "lithia: a node's version went back"
    );
    // A sub-node's change stamp lands before the node's, which releases read after it (spec §7.6).
    for sub_node in changed {
        node.stamp_value(*sub_node, stamp);
    }
    // Readers load it with at least acquire ordering.
    shared_node.visible_state.version.store(stamp, Ordering::Release);
    stamp
}

/// `stamp_version` for a change of an output, `sub_node`: its `first`, which ends the output's own `Pending`, moves the
/// host-node's state stamp too, which a reader of the output's state reads (spec §3.7 rule 5, §7.6).
#[inline]
pub(crate) fn stamp_output(node: &dyn AnyNode, sub_node: SubNode, first: bool) -> Stamp {
    let stamp: Stamp = stamp_version(node, &[sub_node]);
    if first {
        node.visible_state().stamps.set_state_or_error(SubNode::STATE, stamp);
    }
    stamp
}

/// How a value compares with the one it would replace: whether they are equal, the parts in which they differ, and
/// whether a reader shares the current one, which is then not replaced in place (spec §6.1, §6.4, §7.6).
pub(crate) struct Comparison {
    equal: bool,
    shared: bool,
    parts: crate::access::sub_nodes::SubNodeSet,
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
    let shared_node: crate::engine::graph::node::SharedDomains<'_> = node.shared_domains();
    let Some(equals) = equals else {
        drop(held);
        return Comparison { equal: false, shared: false, parts: shared_node.visible_state.every_part() };
    };
    // Compared on a clone, as the value cell's lock is held only for a clone, or a swap and its
    // stamp (spec §11.4 step 1); the clone goes before the value is replaced, which may then reuse its `Arc`.
    let Some(current) = held.or_else(|| cell.load()) else {
        return Comparison { equal: false, shared: true, parts: shared_node.visible_state.every_part() };
    };
    let _guard: ClosureGuard = ClosureGuard::enter();
    // A node with parts learns which changed, and a value is equal when none did (spec §7.6).
    let differs: Option<crate::access::sub_nodes::SubNodeSet> = equals.differs(&current, next);
    // Held by the cell and this clone, unless a reader shares it.
    Comparison {
        equal: differs.is_none(),
        shared: Ref::is_held_by_another_reader(&current),
        parts: differs.unwrap_or_default(),
    }
}

/// Commits `next` over `cell`'s value, `held` if loaded, under the write lock unless `equals` finds them equal; the
/// change's stamp and the sub-nodes it changed, the own value and the parts a diff names (spec §6.1, §6.4, §7.6).
pub(crate) fn commit<K: NodeValue>(
    node: &dyn AnyNode,
    cell: &ValueCell<K>,
    held: Option<Ref<K>>,
    next: K,
    commit: CommitOrigin<'_, K>,
    equals: Option<&Equals<K>>,
    displaced: &mut Displaced<K>,
) -> Option<(Stamp, SubNodesChanged)> {
    let comparison: Comparison = compare(node, cell, held, &next, equals);
    land(node, cell, next, comparison, commit, displaced)
}

/// Lands `next`, compared with `cell`'s value as `comparison` says, under the write lock; runs no user code, so what
/// is compared first lands whole. Its caller wakes the value's streams once its locks are released (`notify_changes`).
pub(crate) fn land<K: NodeValue>(
    node: &dyn AnyNode,
    cell: &ValueCell<K>,
    next: K,
    Comparison { equal, shared, parts }: Comparison,
    commit: CommitOrigin<'_, K>,
    displaced: &mut Displaced<K>,
) -> Option<(Stamp, SubNodesChanged)> {
    let shared_node: crate::engine::graph::node::SharedDomains<'_> = node.shared_domains();
    // An item is a success, equal or not: it ends `Pending` and clears the error (spec §3.4).
    if let CommitOrigin::Item(_) = commit {
        shared_node.visible_state.succeed(phase::PENDING);
    }
    if equal {
        displaced.discarded = Some(next);
        return None;
    }
    // A host-node's own value has a change stamp of its own, its outputs the others; a node a crate gives parts changes
    // its own value and the parts its diff names (spec §7.6).
    let host: bool = node.has_outputs();
    let mut changed: smallvec::SmallVec<[SubNode; 2]> = smallvec::smallvec![SubNode::NODE];
    if !host {
        changed.extend(parts.iter());
    }
    if let CommitOrigin::Write(code) = commit {
        if !host {
            // A write is a run whose only item is the new value: a success, which clears the error. It overtakes the
            // node's block, before the value shows, so a refresh made by whoever saw it brings a block that runs: one
            // under way the writer stops once the write has landed, and one that has not started never will, as its
            // start, under the write lock too, finds none (spec §7.3 item 5, §8).
            shared_node.scheduling.current_run.advance(Ordering::SeqCst);
            displaced.overtaken_block = code.and_then(|code: &Mutex<BodyAndComparator<K>>| code.lock().body.take());
            shared_node.visible_state.succeed(phase::PENDING | phase::FAILED);
        } else {
            // A host-node's body carries its behaviour, so a write neither stops it nor clears its
            // failure; it ends a pending host-node's `Pending`, an error with it (spec §3.4, §3.7 rule 4).
            shared_node.visible_state.succeed(phase::PENDING);
        }
    }
    let stamp: Stamp = replace(cell, next, shared, displaced, || stamp_version(node, &changed));
    if let CommitOrigin::Item(run) = commit {
        run.note_stamp(stamp);
    }
    Some((stamp, SubNodesChanged::Listed(changed)))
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

/// What landing an emit's outputs changed: the newest stamp, if any, the outputs whose streams to wake, and whether one
/// was emitted for the first time, which wakes the streams of its host-node's state (spec §3.7 rule 5).
pub(crate) struct LandedOutputs {
    pub(crate) newest: Stamp,
    touched: smallvec::SmallVec<[u32; 4]>,
    shown: bool,
}

impl LandedOutputs {
    /// Wakes the streams of what changed, once the write lock is released.
    pub(crate) fn announce(self, node: &dyn AnyNode) {
        let outputs: &[Arc<dyn AnyOutput>] = node.outputs();
        for index in self.touched {
            outputs[index as usize].notify();
        }
        if self.shown {
            node.visible_state().stamps.wake();
        }
    }
}

/// Lands those of an emit's outputs that `differs` says change, together under the node's write lock, each stamped
/// under its cell's lock; what they displaced goes to `left` (spec §3.7 rules 2, 3, §11.4 step 5).
pub(crate) fn land_outputs(
    node: &dyn AnyNode,
    emits: &mut Emits,
    differs: EmitsThatDiffer,
    left: &mut DisplacedOutputs,
) -> LandedOutputs {
    let mut landed: LandedOutputs =
        LandedOutputs { newest: Stamp::NONE, touched: smallvec::SmallVec::new(), shown: false };
    land_together(
        node.outputs(),
        emits,
        differs,
        left,
        |cell: &dyn AnyOutput, emit: Emit, left: &mut DisplacedOutputs| {
            let sub_node: SubNode = SubNode::part_at(emit.index);
            let first: bool = !cell.is_emitted();
            landed.newest = cell.land_any(emit.value, left, &|| stamp_output(node, sub_node, first));
            landed.touched.push(emit.index);
            landed.shown |= first;
        },
    );
    landed
}
