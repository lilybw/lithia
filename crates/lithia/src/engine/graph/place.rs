// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a handle's value lives: a node's own value, or an output of a host-node (spec §3.7, §7.6).

use std::sync::Arc;

use crate::NodeValue;
use crate::api::handle::{NodeHandle, Part};
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{NodeRef, TypedNodeRef};
use crate::engine::graph::outputs::OutputCell;
use crate::engine::word::ValueCell;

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
            Place::Node(node) => node.header(),
            Place::Output(host, _) => host.header(),
        }
    }

    /// Its identity: the node's, or the output's own, since an output is a node to whoever uses it (spec §3.7 rule 1).
    pub(crate) fn id(&self) -> NodeId {
        match self {
            Place::Node(node) => node.header().id,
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

    /// The cell that holds the value: the node's own, or the output's.
    pub(crate) fn cell(&self) -> &ValueCell<K> {
        match self {
            Place::Node(node) => node.value(),
            Place::Output(_, cell) => &cell.value,
        }
    }
}
