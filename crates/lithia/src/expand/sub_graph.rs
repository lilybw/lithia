// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a sub-graph's expansion calls: making the sub-graph, checking a typed field, the handle a named sub-graph's
//! field holds, and recording a field path a body reaches (spec §3.7, §4.2, §4.3).

use crate::NodeValue;
use crate::api::handle::{Accessor, DerivedHandle, Readable, SourceHandle};
use crate::api::sub_graph::{SubGraph, SubNodes};

/// Makes the sub-graph of `host` and its sub-nodes `subs`.
#[doc(hidden)]
pub fn sub_graph<N, F: SubNodes>(host: N, subs: F) -> SubGraph<N, F> {
    SubGraph::from_parts(host, subs)
}

/// A typed field's node, checked to hold `T`, whatever node its form makes (spec §3.7).
/// `let w: SourceHandle<u64> = typed_field::<u64, _>(node!(2));`
#[doc(hidden)]
pub fn typed_field<T: NodeValue, R: Readable<Value = T>>(node: R) -> R {
    node
}

/// A value a named sub-graph's field holds as a handle: a handle as it is, a reference to one cloned (spec §4.3).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a named sub-graph's field holds a node's handle, and `{Self}` is neither a handle nor a reference to one",
    label = "not a handle",
    note = "a field takes a `SourceHandle`, a `DerivedHandle`, an `Accessor` or a sub-graph, or a reference to one, which it clones"
)]
pub trait HasHandle {
    /// The handle the field holds.
    type Handle;
    /// The handle itself, or a clone of the one referred to.
    fn __lithia_owned(self) -> Self::Handle;
}

macro_rules! owned_handle {
    ($($ty:ident),*) => {$(
        #[diagnostic::do_not_recommend]
        impl<K: NodeValue> HasHandle for $ty<K> {
            type Handle = $ty<K>;
            fn __lithia_owned(self) -> $ty<K> {
                self
            }
        }
    )*};
}

owned_handle!(SourceHandle, DerivedHandle, Accessor);

#[diagnostic::do_not_recommend]
impl<N, F> HasHandle for SubGraph<N, F> {
    type Handle = SubGraph<N, F>;
    fn __lithia_owned(self) -> SubGraph<N, F> {
        self
    }
}

/// A reference is cloned, since a named type has no lifetime for its fields to borrow by. The impls
/// above are each of a type that is no reference, so none overlaps this one.
#[diagnostic::do_not_recommend]
impl<H: HasHandle + Clone> HasHandle for &H {
    type Handle = H::Handle;
    fn __lithia_owned(self) -> H::Handle {
        H::__lithia_owned(H::clone(self))
    }
}

/// The handle a named sub-graph's field holds for `value`, a handle or a reference to one (spec §4.3).
/// `let y: DerivedHandle<u32> = owned(&doubled);`
#[doc(hidden)]
pub fn owned<H: HasHandle>(value: H) -> H::Handle {
    value.__lithia_owned()
}

/// Records a sub-node a body reaches by a field path, as one it may write (spec §4.2).
#[doc(hidden)]
pub fn field_of<R: Readable>(sub: &R) {
    if crate::expand::capture::active() {
        crate::expand::capture::record(sub.__lithia_node().node, true);
    }
}
