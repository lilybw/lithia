// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs as `node!` declares and emits them, before and after their host-node is made (spec §3.7).

use std::marker::PhantomData;
use std::sync::Arc;

use crate::NodeValue;
use crate::api::options::Options;
use crate::engine::graph::outputs::{AnyOutput, OutputCell, OutputCells};
use crate::expand::options::PickEquals;

/// One output of a host-node, by its index among the outputs; `T` is the output's value type.
/// `let out: Out<u32> = Out::new(0);`
#[doc(hidden)]
pub struct Out<T>(u32, PhantomData<fn() -> T>);

impl<T> Out<T> {
    /// The output at `index`, the order in which the host-node declares its outputs.
    pub const fn new(index: u32) -> Out<T> {
        Out(index, PhantomData)
    }

    /// Its index among its host-node's outputs.
    pub(crate) fn index(self) -> u32 {
        self.0
    }
}

impl<T> Clone for Out<T> {
    fn clone(&self) -> Out<T> {
        *self
    }
}

impl<T> Copy for Out<T> {}

/// An output as `node!` declares it, before its host-node is made.
#[doc(hidden)]
pub struct OutputDecl(pub(crate) Arc<dyn AnyOutput>, pub(crate) u32);

/// Declares the output `out`: its first value `init`, none where its body's creation run emits
/// it; `never_pending` where every run emits it; its comparator from `options` (spec §3.7).
#[doc(hidden)]
pub fn output_decl<T: NodeValue>(
    out: Out<T>,
    init: Option<T>,
    never_pending: bool,
    options: Options<T>,
    implicit: PickEquals<T>,
) -> OutputDecl {
    let options: Options<T> = options.or_implicit(implicit);
    let cell: OutputCell<T> = OutputCell::new(out.index(), init, never_pending, options.equals);
    OutputDecl(Arc::new(cell), out.index())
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

/// One output's new value in an `emit { … }`, before it commits with the others it names.
#[doc(hidden)]
pub struct Emitted(pub(crate) crate::engine::graph::outputs::Emit);

/// `value` for output `out`, as `emit { … }` names it. `let e: Emitted = emitted(Out::<u32>::new(0), 3);`
#[doc(hidden)]
pub fn emitted<T: NodeValue>(out: Out<T>, value: T) -> Emitted {
    Emitted(crate::engine::graph::outputs::Emit { index: out.index(), value: Arc::new(value) })
}

/// Commits one `emit { … }`, the outputs it names together, to the host-node whose body is running: a write,
/// visible at once (spec §3.7 rule 2, §6.1). `emit([emitted(Out::<u32>::new(0), 3)]);`
#[doc(hidden)]
#[track_caller]
pub fn emit<const N: usize>(emits: [Emitted; N]) {
    crate::engine::run::emit::emit(emits.into_iter().map(|emitted: Emitted| emitted.0).collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::clone_on_copy)]
    fn an_output_clones_to_itself() {
        let out: Out<u32> = Out::new(5);
        assert_eq!(out.clone().index(), 5);
        assert_eq!(Out::<String>::new(0).clone().index(), 0);
    }
}
