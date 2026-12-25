// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The read and write path of a handle's value: one routine for a node's own value and an output's, every read
//! honouring the `disposed` option (spec §3.7 rule 4, §6.1, §10.5).

use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::changes::Changes;
use crate::api::options::Equals;
use crate::engine::context::{self, ClosureGuard};
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{CommitOrigin, Displaced, NodeRef, stamp_output};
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
                ghost_check(node.header())?;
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
            Err(DisposedError) => ghost_read_panic(self.header()),
        }
    }

    /// Calls `f` with the current value, borrowed, under a closure guard, so it cannot write.
    #[track_caller]
    pub(crate) fn read_with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
        let header: &Header = self.header();
        if ghost_check(header).is_err() {
            ghost_read_panic(header);
        }
        let read: R = {
            let _guard: ClosureGuard = ClosureGuard::enter();
            self.cell().with(|value: Option<&K>| match value {
                Some(value) => f(value),
                None => ghost_read_panic(header),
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
        let header: &Header = self.header();
        if context::begin_write(header.id, "a lithia write") {
            // A cut writer's rerun: it wrote this node already in the propagation window it was cut in.
            return if header.is_ghost() { Err(DisposedError) } else { Ok(()) };
        }
        let _creations: ClosureCreations = ClosureCreations::new();
        let mut displaced: Displaced<K> = Displaced::default();
        let change: Option<(Stamp, SubNodesChanged)> = {
            let _write: MutexGuard<'_, ()> = header.write_lock.lock();
            if header.is_ghost() {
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
            self.land(current, next, &mut displaced)
        };
        displaced.release(header.runtime());
        if let Some((stamp, changed)) = change {
            self.announce(stamp, changed);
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
                crate::engine::graph::node::commit(
                    node.header(),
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
                let header: &Header = host.header();
                let sub_node: SubNode = SubNode::part_at(cell.index);
                // Its first change ends the output's own `Pending`, which moves its host-node's state stamp (spec §3.7
                // rule 5); the output changes alone, under its own change stamp.
                let first: bool = !cell.emitted();
                let (stamp, previous): (Option<Stamp>, Option<Arc<K>>) =
                    cell.land(next, || -> Stamp { stamp_output(header, sub_node, first) });
                displaced.previous = previous;
                let changed: SubNodesChanged = SubNodesChanged::one(sub_node);
                let changed: SubNodesChanged = if first { changed.with(SubNode::STATE) } else { changed };
                stamp.map(|stamp: Stamp| (stamp, changed))
            }
        }
    }

    /// Records a change that landed, once the write lock is released: it wakes the value's streams, and a node's run
    /// stops, but a host-node's body keeps running and its failure stays (spec §3.7 rule 4).
    fn announce(&self, stamp: Stamp, changed: SubNodesChanged) {
        match self {
            ValueLocation::Node(node) => {
                node.header().notify_changes();
                let erased: NodeRef = node.clone();
                // A plain source node is never framed or seeded, so it never has a run to stop; a
                // host-node's body is never stopped by a write (spec §3.7 rule 4).
                if node.header().has_body() && !node.header().has_outputs() {
                    protocol::lifecycle::kill_overtaken_run(&erased);
                }
                batch::record_write(&erased, stamp, changed);
            }
            ValueLocation::Output(host, cell) => {
                cell.notify();
                if changed.contains(SubNode::STATE) {
                    host.header().stamps.wake();
                }
                batch::record_write(host, stamp, changed);
            }
        }
    }

    #[track_caller]
    pub(crate) fn ghost_write_panic(&self) -> ! {
        panic!("lithia: write to a disposed node ({})", self.header().site)
    }
}

/// Current value of output `cell` of `host`, honouring the host-node's `disposed` option (spec §10.5).
#[inline(never)]
fn read_output<K: NodeValue>(host: &NodeRef, cell: &OutputCell<K>) -> Result<Ref<K>, DisposedError> {
    ghost_check(host.header())?;
    cell.value.load().ok_or(DisposedError)
}

/// Panics for a read of a disposed node under `disposed: FAIL` (spec §10.5).
#[cold]
#[inline(never)]
#[track_caller]
fn ghost_read_panic(header: &Header) -> ! {
    panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", header.site)
}

/// `Err(DisposedError)` where a disposed node's `disposed` option makes reads fail (spec §10.5).
#[inline]
fn ghost_check(header: &Header) -> Result<(), DisposedError> {
    if header.is_ghost() {
        if header.shape.ghost_fails() {
            return Err(DisposedError);
        }
        diag::ghost_read(header.site, header.shape.disposed);
    }
    Ok(())
}
