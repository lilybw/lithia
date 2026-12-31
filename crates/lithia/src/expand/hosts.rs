// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The handles of a host-node's outputs, which `node!` returns with it (spec §3.7).

use std::sync::Arc;

use crate::NodeValue;
use crate::api::handle::{DerivedHandle, SourceHandle};
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::outputs::{OutputCell, typed_cell};
use crate::engine::graph::place::ValueLocation;
use crate::expand::outputs::OutputIndex;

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
