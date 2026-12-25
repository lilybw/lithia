// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node's parts answer, known to the compiler in a run path made for one shape of node, asked of the node in one
//! that serves them all (spec §5).

use crate::engine::graph::node::{AnyNode, Node};
use crate::engine::graph::parts::{
    BodyPart, ChromaPart, InputEdges, InputsPart, KeyedPart, NamedOutputs, OptionalPart, OutputsPart,
};

/// Answers about the node a run path serves. `fn first<S: NodeShape>(node: &dyn AnyNode) { if S::has_outputs(node) { … } }`
pub(crate) trait NodeShape {
    fn has_outputs(node: &dyn AnyNode) -> bool;
    fn named_outputs(node: &dyn AnyNode) -> Option<&NamedOutputs>;
    fn is_async_source(node: &dyn AnyNode) -> bool;
    fn inputs(node: &dyn AnyNode) -> Option<&InputEdges>;
}

/// Every node: each answer is a call.
pub(crate) struct AskTheNode;

impl NodeShape for AskTheNode {
    #[inline(always)]
    fn has_outputs(node: &dyn AnyNode) -> bool {
        node.has_outputs()
    }

    #[inline(always)]
    fn named_outputs(node: &dyn AnyNode) -> Option<&NamedOutputs> {
        node.named_outputs()
    }

    #[inline(always)]
    fn is_async_source(node: &dyn AnyNode) -> bool {
        node.is_async_source()
    }

    #[inline(always)]
    fn inputs(node: &dyn AnyNode) -> Option<&InputEdges> {
        node.inputs()
    }
}

/// A node of this very record: every answer is known, and its parts are read in place.
impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> NodeShape
    for Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    #[inline(always)]
    fn has_outputs(_node: &dyn AnyNode) -> bool {
        Outputs::is_present()
    }

    #[inline(always)]
    fn named_outputs(node: &dyn AnyNode) -> Option<&NamedOutputs> {
        record::<Self>(node).outputs.get()
    }

    #[inline(always)]
    fn is_async_source(_node: &dyn AnyNode) -> bool {
        <Chroma::Block<Inputs> as OptionalPart<crate::engine::graph::parts::AsyncBlock>>::is_present()
    }

    #[inline(always)]
    fn inputs(node: &dyn AnyNode) -> Option<&InputEdges> {
        record::<Self>(node).inputs.get()
    }
}

/// `node` as the record `Record`, which it is: a run path is entered through the node's own vtable.
#[inline(always)]
#[allow(unsafe_code)]
fn record<Record: AnyNode>(node: &dyn AnyNode) -> &Record {
    debug_assert!((node as &dyn std::any::Any).is::<Record>(), "lithia: a run path made for another record");
    // SAFETY: `AnyNode::run_here` alone names a record's shape, its own, and passes itself on as `node`.
    unsafe { &*std::ptr::from_ref(node).cast::<Record>() }
}
