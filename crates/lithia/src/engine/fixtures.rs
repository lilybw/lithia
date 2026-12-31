// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes for the engine's unit tests, which need no runtime.

use crate::NodeValue;
use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{Options, Policies};
use crate::api::site::SupportHeldCounter;
use crate::engine::graph::parts::chroma;
use crate::expand::awaited::{AllThere, ReturnsValue};
use crate::expand::capture::Captured;
use crate::expand::create::node_handle_of;
use crate::expand::derived_body::DerivedBody;
use crate::expand::options::no_implicit;
use crate::expand::outputs::{OutputDecl, OutputIndex};
use crate::expand::source_block::BlockInTheCall;

fn here() -> &'static str {
    "tests"
}

static HELD: SupportHeldCounter = SupportHeldCounter::new();

/// The site every fixture node is made at.
pub(crate) static SITE: crate::Site =
    crate::Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

/// A second site, apart from `SITE`.
pub(crate) static OTHER_SITE: crate::Site =
    crate::Site::__new(file!(), line!(), column!(), module_path!(), here, "other", "", "", &HELD);

/// A source node, anchored by its handle.
pub(crate) fn source() -> SourceHandle<u32> {
    source_with(Policies::new())
}

/// A source node with the shape `shape`, anchored by its handle.
pub(crate) fn source_with(shape: Policies) -> SourceHandle<u32> {
    source_holding(0, Options::new(shape))
}

/// A source node holding `value`, which changes unless `options` give a comparator that says otherwise.
pub(crate) fn source_holding<K: NodeValue>(value: K, options: Options<K>) -> SourceHandle<K> {
    crate::expand::create::source(&SITE, &Captured::default(), Some(value), (), options, no_implicit, ())
}

/// A source host-node with the output `output`, whose block emits nothing: `value` and what `output` starts with are
/// where it starts.
pub(crate) fn source_host<K: NodeValue>(value: K, output: OutputDecl) -> SourceHandle<K> {
    let block: BlockInTheCall<AllThere, fn() -> Option<K>> = BlockInTheCall(AllThere, || None);
    let options: Options<K> = Options::new(Policies::new());
    crate::expand::create::source(&SITE, &Captured::default(), Some(value), block, options, no_implicit, [output])
}

/// A node reading `inputs`, holding 0 until its first run, which calls `body`; it needs a runtime.
pub(crate) fn derived_running(
    inputs: &[NodeHandle],
    body: impl Fn() -> u32 + Send + Sync + 'static,
    options: Options<u32>,
) -> DerivedHandle<u32> {
    let body: DerivedBody<u32, chroma::Sync> = ReturnsValue.__lithia_body(body, OutputIndex::node());
    crate::expand::create::derived(&SITE, inputs, &Captured::default(), 0, body, options, no_implicit, ())
}

/// A node reading `input` that fails through its parents as `resilience` says, with the runtime it lives under; its
/// seed is not delivered, so it is decided as any node is.
pub(crate) fn reader_with(
    input: &SourceHandle<u32>,
    resilience: crate::api::options::resilience::Resilience,
) -> (DerivedHandle<u32>, tokio::runtime::Runtime) {
    let runtime: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let reader: DerivedHandle<u32> = {
        let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
        derived_running(&[node_handle_of(input)], || 0, Options::new(Policies::new().resilience(resilience)))
    };
    let erased: crate::engine::graph::node::NodeRef = reader.node.erased();
    let mut sched: crate::engine::graph::scheduling::SchedulingLockGuard<'_> = erased.scheduling().lock();
    (sched.creation_undelivered, sched.queued) = (false, false);
    drop(sched);
    (reader, runtime)
}

/// Like `reader_with`, failing through any parent that fails.
pub(crate) fn reader_of(input: &SourceHandle<u32>) -> (DerivedHandle<u32>, tokio::runtime::Runtime) {
    reader_with(input, crate::api::options::resilience::NONE)
}
