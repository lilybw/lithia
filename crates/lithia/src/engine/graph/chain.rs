// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's chain of single parents, and where it begins: whether a write may go unframed (spec §7.2, Framing).

use std::sync::Arc;

use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::scheduling::waves::Wave;

/// Where a node's chain of single parents begins: a write there may go unframed (spec §7.2, Framing).
pub(crate) enum Chain {
    /// It has no parents.
    Root,
    /// Its one parent's chain begins at this node.
    Link(WeakNodeRef),
    /// It has two edges or `batches: WHOLE`: no unframed write reaches it.
    Unchained,
}

impl Chain {
    /// The chain root of a node with `parents`, sorted and distinct, which `joins` where it has two edges or `batches:
    /// WHOLE`.
    pub(crate) fn of(parents: &[NodeRef], joins: bool) -> Chain {
        match parents {
            [] => Chain::Root,
            [parent] if !joins => match parent.chain_root() {
                Chain::Root => Chain::Link(Arc::downgrade(parent)),
                Chain::Link(root) => Chain::Link(root.clone()),
                Chain::Unchained => Chain::Unchained,
            },
            _ => Chain::Unchained,
        }
    }
}

/// The node `node`'s chain begins at, if one does and it is alive.
pub(crate) fn chain_root(node: &NodeRef) -> Option<NodeRef> {
    match node.chain_root() {
        Chain::Root => Some(node.clone()),
        Chain::Link(root) => root.upgrade(),
        Chain::Unchained => None,
    }
}

/// Whether an unframed write may still be on its way to `node`: its chain root holds a wave whose
/// propagation window has not settled. Framed, the write would show as `node`'s entry (spec §7.2, Framing).
#[cfg_attr(not(any(feature = "test-util", lithia_loom)), allow(dead_code))]
pub(crate) fn wave_under_way(node: &NodeRef) -> bool {
    // The wave's propagation window keeps a token open from the write's delivery until the last release it
    // causes has opened its child's entry (spec §11.4 step 6), so no part of the write is missed.
    chain_root(node).is_some_and(|root: NodeRef| {
        root.scheduling().lock().waves().iter().any(|wave: &Wave| wave.under_way().is_some())
    })
}
