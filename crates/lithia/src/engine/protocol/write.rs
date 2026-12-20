// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a handle's value lives: a node's own value, or an output of a host-node (spec §3.7, §7.6).

use std::sync::Arc;

use crate::Ref;
use crate::api::handle::changes::Changes;
use crate::api::handle::{NodeHandle, Part};
use crate::engine::context::{self, ClosureGuard};
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{Header, NodeRef, TypedNodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::protocol::batch::{self, ClosureCreations};
use crate::engine::sync::MutexGuard;
use crate::{Ghosted, NodeValue, engine::diag};

/// A node's own value, or one output of a host-node: the output's cell and its host-node.
pub(crate) enum Place<K: NodeValue> {
    Node(TypedNodeRef<K>),
    Output(NodeRef, Arc<OutputCell<K>>),
}

impl<K: NodeValue> Clone for Place<K> {
    fn clone(&self) -> Place<K> {
        match self {
            Place::Node(node) => Place::Node(node.clone()),
            Place::Output(host, cell) => Place::Output(host.clone(), cell.clone()),
        }
    }
}

impl<K: NodeValue> Place<K> {
    /// The header of the node that schedules it: the node, or the output's host-node.
    pub(crate) fn header(&self) -> &Header {
        match self {
            Place::Node(node) => &node.header,
            Place::Output(host, _) => host.header(),
        }
    }

    /// Its identity: the node's, or the output's own, since an output is a node to whoever uses it (spec §3.7 rule 1).
    pub(crate) fn id(&self) -> NodeId {
        match self {
            Place::Node(node) => node.header.id,
            Place::Output(_, cell) => cell.id,
        }
    }

    /// That node, type-erased: what a handle anchors and a body depends on.
    pub(crate) fn erased(&self) -> NodeRef {
        match self {
            Place::Node(node) => node.clone(),
            Place::Output(host, _) => host.clone(),
        }
    }

    /// The node itself, for a handle to a node's own value.
    #[allow(dead_code)]
    pub(crate) fn typed(&self) -> Option<&TypedNodeRef<K>> {
        match self {
            Place::Node(node) => Some(node),
            Place::Output(..) => None,
        }
    }

    /// The handle `node!` takes as a dependency: an output's names its sub-node (spec §3.7 rule 7).
    pub(crate) fn handle(&self) -> NodeHandle {
        match self {
            Place::Node(node) => NodeHandle(node.clone(), None, Part::Value),
            Place::Output(host, cell) => NodeHandle(host.clone(), Some(cell.index), Part::Value),
        }
    }

    /// Current value, honouring the `disposed` option (spec §10.5).
    // Inlined into `get()`; an output's read stays out of line.
    #[inline]
    pub(crate) fn read(&self) -> Result<Ref<K>, Ghosted> {
        match self {
            Place::Node(node) => node.read(),
            Place::Output(host, cell) => read_output(host, cell),
        }
    }

    #[inline]
    #[track_caller]
    pub(crate) fn read_or_panic(&self) -> Ref<K> {
        match self.read() {
            Ok(value) => value,
            Err(Ghosted) => ghost_read_panic(self.header()),
        }
    }

    /// Calls `f` with the current value, borrowed, under a closure guard, so it cannot write.
    #[track_caller]
    pub(crate) fn read_with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
        match self {
            Place::Node(node) => node.read_with(f),
            Place::Output(host, cell) => {
                let header: &Header = host.header();
                if ghost_check(header).is_err() {
                    panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", header.site);
                }
                let read: R = {
                    let _guard: ClosureGuard = ClosureGuard::enter();
                    cell.value.with(|value: Option<&K>| match value {
                        Some(value) => f(value),
                        None => panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", header.site),
                    })
                };
                // What the closure let go of drops once the value is no longer borrowed (spec §10.3).
                crate::engine::lifetime::drops::run_gathered();
                read
            }
        }
    }

    /// Applies a write: to a source node, a run whose only item is the new value (spec §6.1); to a
    /// source output, a change of that output alone, which stops nothing (spec §3.7 rule 4).
    #[track_caller]
    pub(crate) fn write(&self, guarded: bool, compute: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        match self {
            Place::Node(node) => node.write(guarded, compute),
            Place::Output(host, cell) => write_output(host, cell, guarded, compute),
        }
    }

    #[track_caller]
    pub(crate) fn ghost_write_panic(&self) -> ! {
        panic!("lithia: write to a disposed node ({})", self.header().site)
    }

    /// A stream of its values from now on.
    pub(crate) fn changes(&self) -> Changes<K> {
        Changes::new(self)
    }
}

/// Current value of output `cell` of `host`, honouring the host-node's `disposed` option (spec §10.5).
#[inline(never)]
fn read_output<K: NodeValue>(host: &NodeRef, cell: &OutputCell<K>) -> Result<Ref<K>, Ghosted> {
    ghost_check(host.header())?;
    cell.value.load().ok_or(Ghosted)
}

/// Panics for a read of a disposed node under `disposed: FAIL` (spec §10.5).
#[cold]
#[inline(never)]
#[track_caller]
fn ghost_read_panic(header: &Header) -> ! {
    panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", header.site)
}

/// `Err(Ghosted)` where a disposed node's `disposed` option makes reads fail (spec §10.5).
fn ghost_check(header: &Header) -> Result<(), Ghosted> {
    if header.is_ghost() {
        if header.shape.ghost_fails() {
            return Err(Ghosted);
        }
        diag::ghost_read(header.site, header.shape.disposed);
    }
    Ok(())
}

/// Writes output `cell` of `host`: the output changes alone, under its own change stamp; the host-node's
/// body keeps running and its failure stays (spec §3.7 rule 4).
#[track_caller]
fn write_output<K: NodeValue>(
    host: &NodeRef,
    cell: &OutputCell<K>,
    guarded: bool,
    compute: impl FnOnce(&K) -> K,
) -> Result<(), Ghosted> {
    context::assert_not_in_closure("a lithia write");
    let header: &Header = host.header();
    if context::suppressed(header.id) {
        // A cut writer's rerun: it wrote this node already in the epoch it was cut in.
        return if header.is_ghost() { Err(Ghosted) } else { Ok(()) };
    }
    let _creations: ClosureCreations = ClosureCreations::new();
    let sub_node: crate::access::sub_nodes::SubNodeSet = crate::engine::graph::outputs::sub_node_of(cell.index);
    // Its first change ends the output's own `Pending`, which moves its host-node's state stamp (spec §3.7 rule 5).
    let first: bool;
    let (stamp, displaced): (Option<Stamp>, Option<Arc<K>>) = {
        let _write: MutexGuard<'_, ()> = header.write.lock();
        if header.is_ghost() {
            return Err(Ghosted);
        }
        let Some(current) = cell.value.load() else {
            return Err(Ghosted);
        };
        let next: K = if guarded {
            let _guard: ClosureGuard = ClosureGuard::enter();
            compute(&current)
        } else {
            compute(&current)
        };
        drop(current);
        // Stamped before any reader can see the value, as a node's own write is (spec §11.4 step 5).
        first = !cell.emitted();
        cell.land(next, || -> Stamp { crate::engine::graph::node::stamp_output(header, sub_node, first) })
    };
    if let Some(displaced) = displaced {
        crate::engine::lifetime::drops::drop_value(displaced, header.runtime.as_ref());
    }
    if let Some(stamp) = stamp {
        cell.notify();
        let changed: crate::access::sub_nodes::SubNodeSet = if first {
            header.stamps.wake();
            sub_node.with(crate::access::sub_nodes::SubNode::STATE)
        } else {
            sub_node
        };
        batch::record_write(host, stamp, changed);
    }
    Ok(())
}
