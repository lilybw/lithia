// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs as `node!` declares and emits them, before and after their host-node is made, and the emits of a node's own
//! value, its output `node` (spec §3.6, §3.7).

use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::options::{Options, Policies};
use crate::engine::graph::outputs::{AnyOutput, AnyValue, OutputCell, OutputCells, OutputShape};
use crate::expand::options::PickDefaultComparator;
use crate::{NodeValue, Site};

/// What a body emits: an output of its node, by its index among the outputs, or its node's own value; `T` is the
/// value's type. `let out: OutputIndex<u32> = OutputIndex::new(0);`
#[doc(hidden)]
pub struct OutputIndex<T>(SubNode, PhantomData<fn() -> T>);

impl<T> OutputIndex<T> {
    /// The output at `index`, the order in which the host-node declares its outputs.
    pub const fn new(index: u32) -> OutputIndex<T> {
        OutputIndex(SubNode::part_at(index), PhantomData)
    }

    /// The node's own value, `node` in an emit. `let own: OutputIndex<u32> = OutputIndex::node();`
    pub const fn node() -> OutputIndex<T> {
        OutputIndex(SubNode::NODE, PhantomData)
    }

    /// The node's own value, of the type a typed field writes. `let own: OutputIndex<u32> = OutputIndex::node_of(PhantomData);`
    pub const fn node_of(_: PhantomData<T>) -> OutputIndex<T> {
        OutputIndex::node()
    }

    /// Its index among its host-node's outputs; none for a node's own value.
    pub(crate) fn index(self) -> Option<u32> {
        self.0.part_index()
    }
}

impl<T: NodeValue> OutputIndex<T> {
    /// What a keyed creation compares of the output, whose options `policies` hold (spec §10.1, Keyed nodes).
    pub fn __lithia_shape(self, policies: Policies) -> OutputShape {
        OutputShape { value_type: TypeId::of::<T>(), resilience: policies.resilience, disposed: policies.disposed }
    }
}

impl<T> Clone for OutputIndex<T> {
    fn clone(&self) -> OutputIndex<T> {
        *self
    }
}

impl<T> Copy for OutputIndex<T> {}

/// An output as `node!` declares it, before its host-node is made.
#[doc(hidden)]
pub struct OutputDecl(pub(crate) Arc<dyn AnyOutput>, pub(crate) u32);

/// Declares the output `out`, whose site is `site`: its first value `init`, none where its body's creation run emits
/// it; `always_emitted` where every run emits it; its comparator and its policies from `options` (spec §3.7).
#[doc(hidden)]
pub fn output_decl<T: NodeValue>(
    site: &'static Site,
    out: OutputIndex<T>,
    init: Option<T>,
    always_emitted: bool,
    options: Options<T>,
    default_comparator: PickDefaultComparator<T>,
) -> OutputDecl {
    let Some(index) = out.index() else { unreachable!("lithia: a node's own value declared as an output") };
    let options: Options<T> = options.or_implicit(default_comparator);
    let cell: OutputCell<T> = OutputCell::new(index, site, init, always_emitted, options.equals, options.shape);
    OutputDecl(Arc::new(cell), index)
}

/// Orders declared outputs by index; each index is declared once, from zero up.
pub(crate) fn outputs_of(decls: Vec<OutputDecl>) -> OutputCells {
    let mut decls: Vec<OutputDecl> = decls;
    decls.sort_by_key(|decl: &OutputDecl| decl.1);
    debug_assert!(
        decls.iter().enumerate().all(|(i, decl): (usize, &OutputDecl)| decl.1 as usize == i),
        "lithia: outputs are declared once each, from zero up"
    );
    decls.into_iter().map(|decl: OutputDecl| decl.0).collect()
}

/// One new value of an `emit { … }`, before it is written; no index for the node's own.
#[doc(hidden)]
pub struct Emitted(pub(crate) Option<u32>, pub(crate) AnyValue);

/// `value` for `out`, as `emit { … }` names it. `let e: Emitted = emitted(OutputIndex::<u32>::new(0), 3);`
#[doc(hidden)]
pub fn emitted<T: NodeValue>(out: OutputIndex<T>, value: T) -> Emitted {
    Emitted(out.index(), Arc::new(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::clone_on_copy)]
    fn an_output_clones_to_itself() {
        let out: OutputIndex<u32> = OutputIndex::new(5);
        assert_eq!(out.clone().index(), Some(5));
        assert_eq!(OutputIndex::<String>::new(0).clone().index(), Some(0));
        assert_eq!(OutputIndex::<String>::node().clone().index(), None);
    }
}
