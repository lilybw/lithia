// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!`, `types!`, `#[lithia::main]` and `#[lithia::test]` expansions name, as `::lithia::__private`; not
//! part of the public API.

pub use crate::__lithia_linbo_subtles as linbo_subtles;
pub use crate::__lithia_named_view as named_view;
pub use crate::api::handle::node_of::{PlainNode, TraceableOrigin};
pub use crate::api::handle::sealed::Sealed;
pub use crate::api::handle::{Identified, NodeHandle};
pub use crate::api::options::{Options, Policies};
pub use crate::api::site::SupportHeldCounter;
pub use crate::api::sub_graph::{HandleViews, SubNodes, SubViews, SubtleIds};
pub use crate::engine::graph::NODE_ALLOCATIONS;
pub use crate::engine::graph::ids::NodeId;
pub use crate::engine::graph::keyed::{CapturedComparisonInputs, KeyedChangeDetector};
pub use crate::engine::graph::outputs::OutputShape;
pub use crate::engine::run::emit::{RunOfBody, run_of_this_body};
pub use crate::expand::awaited::{
    AllThere, EmitAwaits, EmitsValue, EmittedCandidate, EmittedViaAwait, EmittedViaCall, EmittedViaCallAwait,
    EmittedViaSameType, EmittedViaValue, NothingMore, ReturnedCandidate, ReturnedViaAwait, ReturnedViaSameType,
    ReturnedViaValue, ReturnsValue, SomeAwaited, TakesInitBefore, TypeStillOpen, WrittenAsExpression, WrittenAsName,
    chroma_of, derived_body, emit_value, given_init,
};
pub use crate::expand::capture::{Captured, Capturing, ReadOnly};
pub use crate::expand::create::{derived, derived_async, move_dep, node_handle_of, output, source, source_async};
pub use crate::expand::emitting::{
    EndsWithAnotherType, EndsWithItem, EndsWithNothing, IsNodesValue, LastItem, ReturnedValueTarget,
    ReturnedValueViaAnotherType, ReturnedValueViaItem, ReturnedValueViaNothing, ReturnsNothing, block_returned,
    source_async_emitting,
};
pub use crate::expand::entry::{HasTestUtil, MethodResolutionStartPaused, entry, entry_test};
pub use crate::expand::hosts::{derived_out, source_out};
pub use crate::expand::inferred::{
    AwaitsReturnedFuture, DerivedBodyTarget, DerivedBodyViaFuture, DerivedBodyViaValue, KeepsReturnedValue,
    TypedDerivedBodyTarget, TypedDerivedBodyViaFuture, TypedDerivedBodyViaOther, TypedDerivedBodyViaValue, as_fn_body,
};
pub use crate::expand::keyed::{
    DetectTarget, DetectViaArc, DetectViaEq, DetectViaHandle, DetectViaOpaque, KeyArg, KeyLookupArg,
    KeyedLookupOutcome, NodeKey, Reclaimed, reclaim_derived, reclaim_source, reclaim_source_block,
};
pub use crate::expand::made::{
    BareNameCandidate, ExistingNodeSource, FieldInferenceOther, FieldInferenceSame, FieldInferenceTarget, GivenInit,
    GivenOptions, HasKeyableSource, HasNoInitGiven, HasNoNodeOptions, InitFor, LiteralCandidate, NoInit, NoOptions,
    RetrieveAsNode, RetrieveByAwait, RetrieveByCall, RetrieveByCallAwait, SourceStart, SourceValueRetrieverViaAwait,
    SourceValueRetrieverViaCall, SourceValueRetrieverViaCallAwait, SourceValueRetrieverViaLiteral,
    SourceValueRetrieverViaNode, Value, source_made,
};
pub use crate::expand::named::{HasUnitHost, SetValues, Untyped, Values, one_batch, read_only_clone, unit_host};
pub use crate::expand::options::{
    DefaultComparator, EqualsByDefault, ImplicitViaEq, ImplicitViaNone, layer, layer_reads, no_implicit,
};
pub use crate::expand::outputs::{Emitted, OutputDecl, OutputIndex, emitted, output_decl};
pub use crate::expand::site::fn_path;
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
