// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a handle's value lives: a node's own value, or an output of a host-node (spec §3.7, §7.6).

use std::sync::Arc;

use crate::api::handle::{HandlePart, NodeHandle};
use crate::api::options::Equals;
use crate::api::options::disposed::Disposed;
use crate::engine::graph::async_block::AsyncBlock;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{AnyNode, NodeRef, TypedNodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::value_cell::ValueCell;
use crate::{NodeValue, Site};

/// A node's own value, or one output of a host-node: the output's cell and its host-node.
pub(crate) enum ValueLocation<K: NodeValue> {
    Node(TypedNodeRef<K>),
    Output(NodeRef, Arc<OutputCell<K>>),
}

impl<K: NodeValue> Clone for ValueLocation<K> {
    fn clone(&self) -> ValueLocation<K> {
        match self {
            ValueLocation::Node(node) => ValueLocation::Node(node.clone()),
            ValueLocation::Output(host, cell) => ValueLocation::Output(host.clone(), cell.clone()),
        }
    }
}

impl<K: NodeValue> ValueLocation<K> {
    /// The node that schedules it: this one, or the output's host-node.
    pub(crate) fn as_node(&self) -> &dyn AnyNode {
        match self {
            ValueLocation::Node(node) => node.as_node(),
            ValueLocation::Output(host, _) => host.as_node(),
        }
    }

    /// The output's index; none for a node's own value.
    #[inline]
    pub(crate) fn output_index(&self) -> Option<u32> {
        match self {
            ValueLocation::Node(_) => None,
            ValueLocation::Output(_, cell) => Some(cell.index),
        }
    }

    /// Its identity: the node's, or the output's own, since an output is a node to whoever uses it (spec §3.7 rule 1).
    pub(crate) fn id(&self) -> NodeId {
        match self {
            ValueLocation::Node(node) => node.as_node().identity().id,
            ValueLocation::Output(_, cell) => cell.id,
        }
    }

    /// Its site: the node's, or the output's own (spec §4.3).
    pub(crate) fn site(&self) -> &'static Site {
        match self {
            ValueLocation::Node(node) => node.as_node().identity().site,
            ValueLocation::Output(_, cell) => cell.site,
        }
    }

    /// What it shows.
    #[inline]
    pub(crate) fn visible_state(&self) -> &VisibleState {
        match self {
            ValueLocation::Node(node) => node.as_node().visible_state(),
            ValueLocation::Output(_, cell) => &cell.visible_state,
        }
    }

    /// Its `disposed` option.
    pub(crate) fn disposed_option(&self) -> Disposed {
        match self {
            ValueLocation::Node(node) => node.as_node().identity().shape.disposed,
            ValueLocation::Output(_, cell) => cell.disposed,
        }
    }

    /// That node, type-erased: what a handle anchors and a body depends on.
    pub(crate) fn erased(&self) -> NodeRef {
        match self {
            ValueLocation::Node(node) => node.clone(),
            ValueLocation::Output(host, _) => host.clone(),
        }
    }

    /// The node itself, for a handle to a node's own value.
    #[allow(dead_code)]
    pub(crate) fn typed(&self) -> Option<&TypedNodeRef<K>> {
        match self {
            ValueLocation::Node(node) => Some(node),
            ValueLocation::Output(..) => None,
        }
    }

    /// The handle `node!` takes as a dependency: an output's names its sub-node (spec §3.7 rule 7).
    pub(crate) fn handle(&self) -> NodeHandle {
        match self {
            ValueLocation::Node(node) => NodeHandle { node: node.clone(), output_index: None, part: HandlePart::Value },
            ValueLocation::Output(host, cell) => {
                NodeHandle { node: host.clone(), output_index: Some(cell.index), part: HandlePart::Value }
            }
        }
    }

    /// The node's comparator, copied, if it has one; none for an output, whose cell compares by its own.
    pub(crate) fn comparator(&self) -> Option<Equals<K>> {
        match self {
            ValueLocation::Node(node) => node.comparator(),
            ValueLocation::Output(..) => None,
        }
    }

    /// The block that feeds the node, for an async source's own value.
    pub(crate) fn block(&self) -> Option<&AsyncBlock<K>> {
        match self {
            ValueLocation::Node(node) => node.async_block(),
            ValueLocation::Output(..) => None,
        }
    }

    /// The cell that holds the value: the node's own, or the output's.
    pub(crate) fn cell(&self) -> &ValueCell<K> {
        match self {
            ValueLocation::Node(node) => node.value(),
            ValueLocation::Output(_, cell) => &cell.value,
        }
    }
}
