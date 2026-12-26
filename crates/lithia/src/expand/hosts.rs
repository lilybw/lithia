// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes and their outputs, called by `node!` expansions of nodes with outputs (spec §3.7).

use std::sync::Arc;

use crate::api::handle::{DerivedHandle, SourceHandle};
use crate::api::options::{KeyOption, Options};
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::outputs::{OutputCell, OutputCells, settle_at_creation, typed_cell};
use crate::engine::graph::parts::{NamedOutputs, NoBody, chroma};
use crate::engine::graph::place::ValueLocation;
use crate::expand::capture::Captured;
use crate::expand::create::source_node;
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::OutputIndex;
use crate::{NodeValue, Site};

/// A source host-node whose block emits nothing itself: `value` and what `outputs` start with are where it starts.
#[cfg(all(test, not(lithia_loom)))]
pub(crate) fn source_host<K: NodeValue>(
    site: &'static Site,
    value: K,
    options: Options<K>,
    outputs: Vec<crate::expand::outputs::OutputDecl>,
) -> SourceHandle<K> {
    let outputs: OutputCells = crate::expand::outputs::outputs_of(outputs);
    source_host_node(site, value, outputs, options, crate::expand::options::no_implicit)
}

/// Creates a source host-node whose block has run, and left its outputs' cells where they start (spec §3.7 rule 4).
#[inline(never)]
pub(super) fn source_host_node<K: NodeValue, Key: KeyOption>(
    site: &'static Site,
    own: K,
    outputs: OutputCells,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
) -> SourceHandle<K> {
    settle_at_creation(&outputs);
    source_node::<K, chroma::Sync, NamedOutputs, NoBody<K>, Key>(
        site,
        &Captured::default(),
        own,
        (),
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
