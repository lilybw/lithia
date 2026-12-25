// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node's parts answer, known to the compiler in a run path made for one shape of node, asked of the node in one
//! that serves them all (spec §5).

use crate::engine::graph::ids::{RunId, Stamp};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::parts::{
    ChromaPart, InputEdges, InputsPart, NamedOutputs, NoOutputs, OptionalPart, OutputsPart, chroma,
};
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::protocol::after_unlock::AfterUnlock;
use crate::engine::protocol::lifecycle;
use crate::engine::run::control::RunControl;
use std::sync::Arc;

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

/// The shape of a node whose parts are these, whatever its value type: what it is, is known, and a part is asked for.
pub(crate) struct ShapeOf<Chroma, Inputs, Outputs>(std::marker::PhantomData<(Chroma, Inputs, Outputs)>);

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart> NodeShape for ShapeOf<Chroma, Inputs, Outputs> {
    #[inline(always)]
    fn has_outputs(_node: &dyn AnyNode) -> bool {
        Outputs::is_present()
    }

    #[inline(always)]
    fn named_outputs(node: &dyn AnyNode) -> Option<&NamedOutputs> {
        if Outputs::is_present() { node.named_outputs() } else { None }
    }

    #[inline(always)]
    fn is_async_source(_node: &dyn AnyNode) -> bool {
        <Chroma::Block<Inputs> as OptionalPart<crate::engine::graph::parts::AsyncBlock>>::is_present()
    }

    #[inline(always)]
    fn inputs(node: &dyn AnyNode) -> Option<&InputEdges> {
        if Inputs::is_present() { node.inputs() } else { None }
    }
}

/// The steps of a synchronous run that do not depend on its value type, compiled in lithia once for each shape.
pub(crate) trait RunSteps: NodeShape {
    fn start_run(
        node: &NodeRef,
        control: &Arc<RunControl>,
        take_code: &mut dyn FnMut() -> Option<RunId>,
        work: &mut AfterUnlock,
    ) -> PropagationWindowTokens;
    fn end_first_poll(
        node: &NodeRef,
        control: &Arc<RunControl>,
        stamp: Stamp,
        work: &mut AfterUnlock,
    ) -> Option<PropagationWindowTokens>;
}

macro_rules! run_steps {
    ($($start:ident, $end:ident: $shape:ty;)*) => {$(
        #[inline(never)]
        fn $start(node: &NodeRef, control: &Arc<RunControl>, mut take_code: &mut dyn FnMut() -> Option<RunId>, work: &mut AfterUnlock) -> PropagationWindowTokens {
            lifecycle::start_run::<$shape>(node, control, &mut take_code, work)
        }
        #[inline(never)]
        fn $end(node: &NodeRef, control: &Arc<RunControl>, stamp: Stamp, work: &mut AfterUnlock) -> Option<PropagationWindowTokens> {
            lifecycle::end_first_poll::<$shape>(node, control, stamp, work)
        }
        impl RunSteps for $shape {
            #[inline(always)]
            fn start_run(node: &NodeRef, control: &Arc<RunControl>, take_code: &mut dyn FnMut() -> Option<RunId>, work: &mut AfterUnlock) -> PropagationWindowTokens { $start(node, control, take_code, work) }
            #[inline(always)]
            fn end_first_poll(node: &NodeRef, control: &Arc<RunControl>, stamp: Stamp, work: &mut AfterUnlock) -> Option<PropagationWindowTokens> { $end(node, control, stamp, work) }
        }
    )*};
}

run_steps! {
    start_a_run, end_a_first_poll: ShapeOf<chroma::Sync, InputEdges, NoOutputs>;
    start_a_host_run, end_a_hosts_first_poll: ShapeOf<chroma::Sync, InputEdges, NamedOutputs>;
}

impl RunSteps for AskTheNode {
    fn start_run(
        node: &NodeRef,
        control: &Arc<RunControl>,
        mut take_code: &mut dyn FnMut() -> Option<RunId>,
        work: &mut AfterUnlock,
    ) -> PropagationWindowTokens {
        lifecycle::start_run::<AskTheNode>(node, control, &mut take_code, work)
    }
    fn end_first_poll(
        node: &NodeRef,
        control: &Arc<RunControl>,
        stamp: Stamp,
        work: &mut AfterUnlock,
    ) -> Option<PropagationWindowTokens> {
        lifecycle::end_first_poll::<AskTheNode>(node, control, stamp, work)
    }
}
