// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!`, `types!`, `#[lithia::main]` and `#[lithia::test]` expansions name, as `::lithia::__private`; not
//! part of the public API.

pub use crate::__lithia_linbo_subtles as linbo_subtles;
pub use crate::__lithia_named_view as named_view;
pub use crate::api::handle::node_of::{PlainNode, TraceableOrigin};
pub use crate::api::handle::sealed::Sealed;
pub use crate::api::handle::{HeldStamp, Identified, NodeHandle};
pub use crate::api::options::{Options, Policies};
pub use crate::api::site::SupportHeldCounter;
pub use crate::api::sub_graph::{HandleViews, SubNodes, SubViews, SubtleIds};
pub use crate::engine::graph::NODE_ALLOCATIONS;
pub use crate::engine::graph::ids::NodeId;
pub use crate::engine::graph::keyed::{CapturedComparisonInputs, KeyedChangeDetector};
pub use crate::engine::graph::outputs::OutputShape;
pub use crate::engine::run::emit::{RunOfBody, returned_value_made_of, run_of_this_body};
pub use crate::expand::awaited::{
    AllThere, EmitAwaits, EmitsValue, EmittedCandidate, EmittedViaAwait, EmittedViaCall, EmittedViaCallAwait,
    EmittedViaSameType, EmittedViaValue, NeededByEmits, NothingMore, ReturnedCandidate, ReturnedViaAwait,
    ReturnedViaSameType, ReturnedViaValue, ReturnsAwaited, ReturnsValue, SomeAwaited, TakesInitBefore, TypeStillOpen,
    WrittenAsExpression, WrittenAsName, chroma_of, emit_value, emit_value_made_of, given_init,
};
pub use crate::expand::capture::{Captured, Capturing, ReadOnly};
pub use crate::expand::create::{derived, move_dep, node_handle_of, output, source};
pub use crate::expand::derived_body::{DerivedBody, WrittenAsync, as_fn_body};
pub use crate::expand::emitting::{
    EndsWithAnotherType, EndsWithItem, EndsWithNothing, IsNodesValue, LastItem, ReturnedValueTarget,
    ReturnedValueViaAnotherType, ReturnedValueViaItem, ReturnedValueViaNothing, ReturnsNothing, block_returned,
};
pub use crate::expand::entry::{HasTestUtil, MethodResolutionStartPaused, entry, entry_test};
pub use crate::expand::fields::{
    FieldAsOutput, FieldOutputs, FieldValue, field_value, link_field_to_host, source_of_fields,
    source_of_fields_beside_nodes,
};
pub use crate::expand::hosts::{derived_out, source_out};
pub use crate::expand::keyed::{
    DetectTarget, DetectViaArc, DetectViaEq, DetectViaHandle, DetectViaOpaque, HandleComparison, KeyArg, KeyLookupArg,
    KeyedLookupOutcome, NodeKey, Reclaimed, reclaim_derived, reclaim_source,
};
pub use crate::expand::made::{
    BareNameCandidate, ExistingNodeSource, FieldInferenceOther, FieldInferenceSame, FieldInferenceTarget, GivenInit,
    GivenOptions, HasNoInitGiven, HasNoNodeOptions, InitFor, LiteralCandidate, NoInit, NoOptions, RetrieveAsNode,
    RetrieveByAwait, RetrieveByCall, RetrieveByCallAwait, SourceStart, SourceValueRetrieverViaAwait,
    SourceValueRetrieverViaCall, SourceValueRetrieverViaCallAwait, SourceValueRetrieverViaLiteral,
    SourceValueRetrieverViaNode, Value,
};
pub use crate::expand::named::{HasUnitHost, SetValues, Untyped, Values, one_batch, read_only_clone, unit_host};
pub use crate::expand::options::{
    DefaultComparator, EqualsByDefault, ImplicitViaEq, ImplicitViaNone, layer, layer_reads, no_implicit,
};
pub use crate::expand::outputs::{BesideFieldsThatFail, Emitted, OutputDecl, OutputIndex, emitted, output_decl};
pub use crate::expand::site::fn_path;
pub use crate::expand::source_block::{AwaitedValue, BlockInTheCall, EmittingBlock};
pub use crate::expand::sub_graph::{HasHandle, field_of, owned, sub_graph, typed_field};
pub use crate::expand::traits::{
    InitDefault, IsCapturable, IsCapturableSend, MethodResolutionCapture, MethodResolutionField, MethodResolutionMove,
    OutputDefault,
};
pub use tokio;

/// linbo's hook, as the `Subtles` impls `types!()` writes name it; only with `linbo-access` (spec §4.3).
#[cfg(feature = "linbo-access")]
pub mod linbo {
    pub use crate::access::linbo::{SubtleHandle, SubtleRole, SubtleVisitor, Subtles};
}

/// Executor and harness for loom models; only under `--cfg lithia_loom`.
#[cfg(lithia_loom)]
pub mod model {
    pub use crate::engine::exec::model::{
        FlickerModel, ModelScope, TaskReference, WordModel, quiet, reset, run_one, task_reference, work_until,
    };
    #[cfg(feature = "test-util")]
    pub use crate::engine::exec::model::{assert_all_freed, shut_down};
}
