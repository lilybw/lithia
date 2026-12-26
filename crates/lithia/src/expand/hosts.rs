// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes and their outputs, called by `node!` expansions of nodes with outputs (spec §3.7).

use std::future::Future;
use std::sync::Arc;

use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{KeyOption, Options};
use crate::engine::graph::node::{BodyCode, BoxFut, NodeRef};
use crate::engine::graph::outputs::{OutputCell, OutputCells, typed_cell};
use crate::engine::graph::parts::{BodyAndValue, NamedOutputs, NoBody, chroma};
use crate::engine::graph::place::ValueLocation;
use crate::engine::run::emit::EmitCollector;
use crate::expand::awaited::awaiting_handed;
use crate::expand::capture::Captured;
use crate::expand::create::{derived_node, source_node};
use crate::expand::emitting::returned_last;
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::{OutputDecl, OutputIndex, outputs_of};
use crate::{NodeValue, Site};

/// Creates a derived host-node with a synchronous body, whose emits feed `outputs` (spec §3.7).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn derived_host<K, B, O, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> K + Send + Sync + 'static,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let code: BodyCode<K> = BodyCode::Sync { call: Arc::new(move || -> Option<K> { Some(body()) }), emits_node: false };
    let outputs: OutputCells = outputs_of(outputs());
    derived_node::<K, chroma::Sync, NamedOutputs, Key>(
        site,
        deps,
        captured,
        init,
        code,
        options,
        default_comparator,
        outputs,
    )
}

/// Creates a derived host-node with an async body; each emit is a write, committed when made (spec §3.7 rule 2).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn derived_host_async<K, B, F, O, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let code: BodyCode<K> = BodyCode::Async {
        future: Arc::new(move || -> BoxFut<Option<K>> { Box::pin(awaiting_handed(returned_last(body()))) }),
        // Its last value is an emit where its outputs still await theirs.
        emits_node: true,
    };
    let outputs: OutputCells = outputs_of(outputs());
    derived_node::<K, chroma::Async, NamedOutputs, Key>(
        site,
        deps,
        captured,
        init,
        code,
        options,
        default_comparator,
        outputs,
    )
}

/// Creates a source host-node, running its synchronous body now: its value and emits are where
/// the node and its outputs start (spec §3.7 rule 4).
#[doc(hidden)]
#[inline]
pub fn source_host<K, B, O, Key>(
    site: &'static Site,
    body: B,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> SourceHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: FnOnce() -> K,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let outputs: OutputCells = outputs_of(outputs());
    // Its emits land in the outputs' cells as they are made, before the node exists (spec §3.7 rule 4).
    let own: K = {
        let _sink: EmitCollector = EmitCollector::creation(site, outputs.clone(), None);
        body()
    };
    source_host_node(site, own, outputs, options, default_comparator)
}

/// The rest of `source_host` once its body has run: the node is made.
#[inline(never)]
pub(super) fn source_host_node<K: NodeValue, Key: KeyOption>(
    site: &'static Site,
    own: K,
    outputs: OutputCells,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
) -> SourceHandle<K> {
    for cell in outputs.iter() {
        cell.settle_first();
    }
    source_node::<K, chroma::Sync, NamedOutputs, NoBody<K>, Key>(
        site,
        &Captured::default(),
        own,
        None,
        options,
        default_comparator,
        outputs,
    )
}

/// Creates a source host-node fed by an async block: its first run, which a write to the node's own value stops;
/// pending with `init` until its first item (spec §3.7 rule 4, §8).
#[doc(hidden)]
#[inline]
pub fn source_host_async<K, F, O, Key>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: F,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> SourceHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    F: Future<Output = K> + Send + 'static,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let code: BodyCode<K> = BodyCode::Once {
        block: crate::expand::create::leased(captured, awaiting_handed(returned_last(block))),
        emits_node: true,
    };
    let outputs: OutputCells = outputs_of(outputs());
    source_node::<K, chroma::Async, NamedOutputs, BodyAndValue<K>, Key>(
        site,
        captured,
        init,
        Some(code),
        options,
        default_comparator,
        outputs,
    )
}

/// The output cell `out` of the host-node `host` refers to.
fn cell_of<K: NodeValue, T: NodeValue>(host: &ValueLocation<K>, out: OutputIndex<T>) -> (NodeRef, Arc<OutputCell<T>>) {
    let erased: NodeRef = host.erased();
    let Some(index) = out.index() else { unreachable!("lithia: a node's own value is read by its own handle") };
    let cell: Arc<OutputCell<T>> = typed_cell(erased.outputs(), index);
    (erased, cell)
}

/// A handle to output `out` of the derived host-node `host`; it keeps the host-node alive (spec §3.7 rule 1).
#[doc(hidden)]
pub fn derived_out<K: NodeValue, T: NodeValue>(host: &DerivedHandle<K>, out: OutputIndex<T>) -> DerivedHandle<T> {
    let (erased, cell): (NodeRef, Arc<OutputCell<T>>) = cell_of(host.place(), out);
    DerivedHandle::outside(&ValueLocation::Output(erased, cell))
}

/// A handle to output `out` of the source host-node `host`; it keeps the host-node alive (spec §3.7 rule 1).
#[doc(hidden)]
pub fn source_out<K: NodeValue, T: NodeValue>(host: &SourceHandle<K>, out: OutputIndex<T>) -> SourceHandle<T> {
    let (erased, cell): (NodeRef, Arc<OutputCell<T>>) = cell_of(host.place(), out);
    SourceHandle::outside(&ValueLocation::Output(erased, cell))
}
