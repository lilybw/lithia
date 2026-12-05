// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes and their outputs, called by `node!` expansions of nodes with outputs (spec §3.7).

use std::future::Future;
use std::sync::Arc;

use crate::expand::capture::Captured;
use crate::expand::create::new_node;
use crate::graph::node::{Body, BoxFut, Kind, NodeRef};
use crate::graph::outputs::{Displaced, Emits, Out, OutputCell, OutputDecl, Outputs, Sink, outputs_of, typed_cell};
use crate::handles::{DerivedNode, HandleCount, NodeHandle, SourceNode};
use crate::options::{Equals, Implicit, Options};
use crate::place::Place;
use crate::{NodeValue, Site};

/// Creates a derived host-node with a synchronous body, whose emits feed `outputs` (spec §3.7).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn derived_host<K, B, I, O>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K>,
    implicit: I,
    outputs: O,
) -> DerivedNode<K>
where
    K: NodeValue,
    B: Fn() -> K + Send + Sync + 'static,
    I: FnOnce(Implicit<K>) -> Option<Equals<K>>,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let body: Body<K> = Body::Sync(Arc::new(body));
    let outputs: Outputs = outputs_of(outputs());
    DerivedNode {
        node: Place::Node(new_node(
            site,
            Kind::Derived,
            deps,
            captured,
            init,
            Some(body),
            options.or_implicit(implicit),
            outputs,
        )),
        internal: HandleCount::new(false),
    }
}

/// Creates a derived host-node with an async body; each poll's emits publish at its end (spec §3.7 rule 2).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn derived_host_async<K, B, F, I, O>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K>,
    implicit: I,
    outputs: O,
) -> DerivedNode<K>
where
    K: NodeValue,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
    I: FnOnce(Implicit<K>) -> Option<Equals<K>>,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let body: Body<K> = Body::Async(Arc::new(move || -> BoxFut<K> { Box::pin(body()) }));
    let outputs: Outputs = outputs_of(outputs());
    DerivedNode {
        node: Place::Node(new_node(
            site,
            Kind::Derived,
            deps,
            captured,
            init,
            Some(body),
            options.or_implicit(implicit),
            outputs,
        )),
        internal: HandleCount::new(false),
    }
}

/// Creates a source host-node, running its synchronous body now: its value and emits are where
/// the node and its outputs start (spec §3.7 rule 4).
#[doc(hidden)]
pub fn source_host<K, B, I, O>(
    site: &'static Site,
    body: B,
    options: Options<K>,
    implicit: I,
    outputs: O,
) -> SourceNode<K>
where
    K: NodeValue,
    B: FnOnce() -> K,
    I: FnOnce(Implicit<K>) -> Option<Equals<K>>,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let outputs: Outputs = outputs_of(outputs());
    let (own, emits): (K, Emits) = {
        let sink: Sink = Sink::enter();
        let own: K = body();
        (own, sink.take())
    };
    let mut displaced: Displaced = Vec::new();
    for emit in emits {
        if let Some(cell) = outputs.get(emit.index as usize) {
            cell.land_any(emit.value, &mut displaced);
        }
    }
    crate::graph::outputs::release(&outputs, displaced, None);
    for cell in outputs.iter() {
        cell.settle_first();
    }
    SourceNode {
        node: Place::Node(new_node(
            site,
            Kind::Source,
            &[],
            &Captured::default(),
            own,
            None,
            options.or_implicit(implicit),
            outputs,
        )),
        internal: HandleCount::new(false),
    }
}

/// Creates a source host-node fed by an async block: its first run, which writes from outside
/// never stop; pending with `init` until its first item (spec §3.7 rule 4, §8).
#[doc(hidden)]
pub fn source_host_async<K, F, I, O>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: F,
    options: Options<K>,
    implicit: I,
    outputs: O,
) -> SourceNode<K>
where
    K: NodeValue,
    F: Future<Output = K> + Send + 'static,
    I: FnOnce(Implicit<K>) -> Option<Equals<K>>,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let body: Body<K> = Body::Once(crate::expand::create::leased(captured, block));
    let outputs: Outputs = outputs_of(outputs());
    SourceNode {
        node: Place::Node(new_node(
            site,
            Kind::AsyncSource,
            &[],
            captured,
            init,
            Some(body),
            options.or_implicit(implicit),
            outputs,
        )),
        internal: HandleCount::new(false),
    }
}

/// The output cell `out` of the host-node `host` refers to.
fn cell_of<K: NodeValue, T: NodeValue>(host: &Place<K>, out: Out<T>) -> (NodeRef, Arc<OutputCell<T>>) {
    let erased: NodeRef = host.erased();
    let cell: Arc<OutputCell<T>> = typed_cell(erased.header().outputs(), out);
    (erased, cell)
}

/// A handle to output `out` of the derived host-node `host`; it keeps the host-node alive (spec §3.7 rule 1).
#[doc(hidden)]
pub fn derived_out<K: NodeValue, T: NodeValue>(host: &DerivedNode<K>, out: Out<T>) -> DerivedNode<T> {
    let (erased, cell): (NodeRef, Arc<OutputCell<T>>) = cell_of(&host.node, out);
    DerivedNode::outside(&Place::Output(erased, cell))
}

/// A handle to output `out` of the source host-node `host`; it keeps the host-node alive (spec §3.7 rule 1).
#[doc(hidden)]
pub fn source_out<K: NodeValue, T: NodeValue>(host: &SourceNode<K>, out: Out<T>) -> SourceNode<T> {
    let (erased, cell): (NodeRef, Arc<OutputCell<T>>) = cell_of(&host.node, out);
    SourceNode::outside(&Place::Output(erased, cell))
}
