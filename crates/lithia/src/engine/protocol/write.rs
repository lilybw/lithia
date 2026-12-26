// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The read and write path of a handle's value: one routine for a node's own value and an output's, every read
//! honouring the `disposed` option (spec §3.7 rule 4, §6.1, §10.5).

use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::changes::Changes;
use crate::api::options::Equals;
use crate::engine::context::{self, ClosureGuard};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::landing::{CommitOrigin, Displaced, stamp_output, stamp_shown};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::drops;
use crate::engine::protocol::batch::{self, ClosureCreations};
use crate::engine::sync::MutexGuard;
use crate::{DisposedError, NodeValue, Ref, engine::diag, engine::protocol};

impl<K: NodeValue> ValueLocation<K> {
    /// Current value, honouring the `disposed` option (spec §10.5).
    // Inlined into `get()`; an output's read stays out of line.
    #[inline]
    pub(crate) fn read(&self) -> Result<Ref<K>, DisposedError> {
        match self {
            ValueLocation::Node(node) => {
                ghost_check(node.as_node())?;
                node.value().load().ok_or(DisposedError)
            }
            ValueLocation::Output(host, cell) => read_output(host, cell),
        }
    }

    #[inline]
    #[track_caller]
    pub(crate) fn read_or_panic(&self) -> Ref<K> {
        match self.read() {
            Ok(value) => value,
            Err(DisposedError) => ghost_read_panic(self.as_node()),
        }
    }

    /// Calls `f` with the current value, borrowed, under a closure guard, so it cannot write.
    #[track_caller]
    pub(crate) fn read_with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
        if ghost_check(self.as_node()).is_err() {
            ghost_read_panic(self.as_node());
        }
        let read: R = {
            let _guard: ClosureGuard = ClosureGuard::enter();
            self.cell().with(|value: Option<&K>| match value {
                Some(value) => f(value),
                None => ghost_read_panic(self.as_node()),
            })
        };
        // What the closure let go of drops once the value is no longer borrowed (spec §10.3).
        drops::run_gathered();
        read
    }

    /// A stream of its values from now on.
    pub(crate) fn changes(&self) -> Changes<K> {
        Changes::new(self)
    }

    /// Applies a write: to a source node, a run whose only item is the new value (spec §6.1); to a
    /// source output, a change of that output alone, which stops nothing (spec §3.7 rule 4).
    #[track_caller]
    pub(crate) fn write(&self, guarded: bool, compute: impl FnOnce(&K) -> K) -> Result<(), DisposedError> {
        if context::begin_write(self.as_node().identity().id, "a lithia write") {
            // A cut writer's rerun: it wrote this node already in the propagation window it was cut in.
            return if self.as_node().visible_state().is_ghost() { Err(DisposedError) } else { Ok(()) };
        }
        let _creations: ClosureCreations = ClosureCreations::new();
        let mut displaced: Displaced<K> = Displaced::default();
        let mut drops_awaited: bool = false;
        let change: Option<(Stamp, SubNodesChanged)> = {
            let _write: MutexGuard<'_, ()> = self.as_node().scheduling().write_lock.lock();
            if self.as_node().visible_state().is_ghost() {
                return Err(DisposedError);
            }
            let Some(current) = self.cell().load() else {
                return Err(DisposedError);
            };
            let next: K = if guarded {
                let _guard: ClosureGuard = ClosureGuard::enter();
                compute(&current)
            } else {
                compute(&current)
            };
            drops_awaited |= matches!(self, ValueLocation::Output(_, cell) if cell.latest.is_awaiting());
            self.land(current, next, &mut displaced)
        };
        displaced.release(self.as_node().identity().runtime());
        if let Some((stamp, changed)) = change {
            self.announce(stamp, changed);
        }
        if let (true, ValueLocation::Output(host, _)) = (drops_awaited, self) {
            // Its run drops what the output no longer awaits as it is polled next, and goes on (spec §3.7 rule 4).
            protocol::lifecycle::wake_run(host);
        }
        Ok(())
    }

    /// Lands `next` over `current` in the node's own value, unless its comparator finds them equal, or in the output's
    /// cell; the change's stamp and the sub-nodes it changed, if any.
    fn land(&self, current: Ref<K>, next: K, displaced: &mut Displaced<K>) -> Option<(Stamp, SubNodesChanged)> {
        // Under the write lock, stamped before any reader can see it (spec §11.4 step 5).
        match self {
            ValueLocation::Node(node) => {
                // The comparator's operand; the commit lets go of it, so it may reuse the value's allocation.
                let equals: Option<Equals<K>> = node.comparator();
                crate::engine::graph::landing::commit(
                    node.as_node(),
                    node.value(),
                    Some(current),
                    next,
                    CommitOrigin::Write(node.code()),
                    equals.as_ref(),
                    displaced,
                )
            }
            ValueLocation::Output(host, cell) => {
                drop(current);
                let sub_node: SubNode = SubNode::part_at(cell.index);
                // Its first change ends the output's own `Pending`, which moves its host-node's state stamp (spec §3.7
                // rule 5); the output changes alone, under its own change stamp.
                let first: bool = cell.shows_with_next();
                // Its latest write now, so it no longer takes what it awaits (spec §3.7 rule 4).
                cell.latest.written();
                let (stamp, previous): (Option<Stamp>, Option<Arc<K>>) =
                    cell.land(next, || -> Stamp { stamp_output(host.as_node(), sub_node, first) });
                displaced.previous = previous;
                let changed: SubNodesChanged = SubNodesChanged::one(sub_node);
                let changed: SubNodesChanged = if first { changed.with(SubNode::STATE) } else { changed };
                match stamp {
                    Some(stamp) => Some((stamp, changed)),
                    // An equal value ends its wait or its failure all the same, which only its state's readers see.
                    None if first => Some((stamp_shown(host.as_node()), SubNodesChanged::one(SubNode::STATE))),
                    None => None,
                }
            }
        }
    }

    /// Records a change that landed, once the write lock is released: it wakes the value's streams, and a write to a
    /// node's own value stops its block, where one to an output stops nothing (spec §3.7 rule 4, §8).
    fn announce(&self, stamp: Stamp, changed: SubNodesChanged) {
        match self {
            ValueLocation::Node(node) => {
                node.as_node().visible_state().notify_changes();
                let erased: NodeRef = node.clone();
                // A plain source node is never framed or seeded, so it never has a run to stop.
                if node.has_body() {
                    protocol::lifecycle::kill_overtaken_run(&erased);
                }
                batch::record_write(&erased, stamp, changed);
            }
            ValueLocation::Output(host, cell) => {
                if changed.contains(SubNode::part_at(cell.index)) {
                    cell.notify();
                }
                if changed.contains(SubNode::STATE) {
                    host.visible_state().stamps.wake();
                }
                batch::record_write(host, stamp, changed);
            }
        }
    }

    #[track_caller]
    pub(crate) fn ghost_write_panic(&self) -> ! {
        panic!("lithia: write to a disposed node ({})", self.as_node().identity().site)
    }
}

/// Current value of output `cell` of `host`, honouring the host-node's `disposed` option (spec §10.5).
#[inline(never)]
fn read_output<K: NodeValue>(host: &NodeRef, cell: &OutputCell<K>) -> Result<Ref<K>, DisposedError> {
    ghost_check(host.as_node())?;
    cell.value.load().ok_or(DisposedError)
}

/// Panics for a read of a disposed node under `disposed: FAIL` (spec §10.5).
#[cold]
#[inline(never)]
#[track_caller]
fn ghost_read_panic(node: &dyn AnyNode) -> ! {
    panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", node.identity().site)
}

/// `Err(DisposedError)` where a disposed node's `disposed` option makes reads fail (spec §10.5).
#[inline]
fn ghost_check(node: &dyn AnyNode) -> Result<(), DisposedError> {
    if node.visible_state().is_ghost() {
        if node.identity().shape.ghost_fails() {
            return Err(DisposedError);
        }
        diag::ghost_read(node.identity().site, node.identity().shape.disposed);
    }
    Ok(())
}
