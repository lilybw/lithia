// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes and their outputs, called by `node!` expansions of nodes with outputs (spec §3.7).

use std::future::Future;
use std::sync::Arc;

use crate::api::handle::{DerivedNode, NodeHandle, SourceNode};
use crate::api::options::{KeyOption, Options};
use crate::engine::graph::node::{Body, BoxFut, NodeRef};
use crate::engine::graph::outputs::{DisplacedOutputs, Emits, OutputCell, Outputs, typed_cell};
use crate::engine::graph::parts::{AsyncDerivedRecord, AsyncSourceRecord, PlainSourceRecord, SyncDerivedRecord};
use crate::engine::graph::place::Place;
use crate::engine::run::emit::Sink;
use crate::expand::capture::Captured;
use crate::expand::create::{derived_node, source_node};
use crate::expand::options::PickEquals;
use crate::expand::outputs::{Out, OutputDecl, outputs_of};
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
    implicit: PickEquals<K>,
    outputs: O,
) -> DerivedNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> K + Send + Sync + 'static,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let body: Body<K> = Body::Sync(Arc::new(body));
    let outputs: Outputs = outputs_of(outputs());
    derived_node::<K, SyncDerivedRecord<K, Key::IdentityPart>, Key>(
        site, deps, captured, init, body, options, implicit, outputs,
    )
}

/// Creates a derived host-node with an async body; each poll's emits publish at its end (spec §3.7 rule 2).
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
    implicit: PickEquals<K>,
    outputs: O,
) -> DerivedNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let body: Body<K> = Body::Async(Arc::new(move || -> BoxFut<K> { Box::pin(body()) }));
    let outputs: Outputs = outputs_of(outputs());
    derived_node::<K, AsyncDerivedRecord<K, Key::IdentityPart>, Key>(
        site, deps, captured, init, body, options, implicit, outputs,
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
    implicit: PickEquals<K>,
    outputs: O,
) -> SourceNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: FnOnce() -> K,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let outputs: Outputs = outputs_of(outputs());
    let (own, emits): (K, Emits) = {
        let sink: Sink = Sink::enter(None);
        let own: K = body();
        (own, sink.take())
    };
    source_host_node(site, own, emits, outputs, options, implicit)
}

/// The rest of `source_host` once its body has run: its emits land, then the node is made.
#[inline(never)]
fn source_host_node<K: NodeValue, Key: KeyOption>(
    site: &'static Site,
    own: K,
    emits: Emits,
    outputs: Outputs,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
) -> SourceNode<K> {
    let mut displaced: DisplacedOutputs = Vec::new();
    for emit in emits {
        if let Some(cell) = outputs.get(emit.index as usize) {
            // Before the node exists, so no reader can see it yet and no stamp is due.
            cell.land_any(emit.value, &mut displaced, &|| crate::engine::graph::ids::Stamp::NONE);
        }
    }
    crate::engine::graph::outputs::release(&outputs, displaced, None);
    for cell in outputs.iter() {
        cell.settle_first();
    }
    source_node::<K, PlainSourceRecord<K, Key::IdentityPart>, Key>(
        site,
        &Captured::default(),
        own,
        None,
        options,
        implicit,
        outputs,
    )
}

/// Creates a source host-node fed by an async block: its first run, which writes from outside
/// never stop; pending with `init` until its first item (spec §3.7 rule 4, §8).
#[doc(hidden)]
#[inline]
pub fn source_host_async<K, F, O, Key>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: F,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
    outputs: O,
) -> SourceNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    F: Future<Output = K> + Send + 'static,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let body: Body<K> = Body::Once(crate::expand::create::leased(captured, block));
    let outputs: Outputs = outputs_of(outputs());
    source_node::<K, AsyncSourceRecord<K, Key::IdentityPart>, Key>(
        site,
        captured,
        init,
        Some(body),
        options,
        implicit,
        outputs,
    )
}

/// The output cell `out` of the host-node `host` refers to.
fn cell_of<K: NodeValue, T: NodeValue>(host: &Place<K>, out: Out<T>) -> (NodeRef, Arc<OutputCell<T>>) {
    let erased: NodeRef = host.erased();
    let cell: Arc<OutputCell<T>> = typed_cell(erased.header().outputs(), out.index());
    (erased, cell)
}

/// A handle to output `out` of the derived host-node `host`; it keeps the host-node alive (spec §3.7 rule 1).
#[doc(hidden)]
pub fn derived_out<K: NodeValue, T: NodeValue>(host: &DerivedNode<K>, out: Out<T>) -> DerivedNode<T> {
    let (erased, cell): (NodeRef, Arc<OutputCell<T>>) = cell_of(host.place(), out);
    DerivedNode::outside(&Place::Output(erased, cell))
}

/// A handle to output `out` of the source host-node `host`; it keeps the host-node alive (spec §3.7 rule 1).
#[doc(hidden)]
pub fn source_out<K: NodeValue, T: NodeValue>(host: &SourceNode<K>, out: Out<T>) -> SourceNode<T> {
    let (erased, cell): (NodeRef, Arc<OutputCell<T>>) = cell_of(host.place(), out);
    SourceNode::outside(&Place::Output(erased, cell))
}
