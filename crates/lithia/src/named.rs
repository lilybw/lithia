// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The kinds of a named sub-graph's type, `Pos<K>`: its nodes, or one of its views (spec §3.7, §4.3).

use crate::handles::{Accessor, DerivedNode, Setter, SourceNode, Writable};
use crate::{Ghosted, NodeValue, Unsettable};

mod sealed {
    pub trait Sealed {}
}

/// What a named sub-graph's type holds, one per role a sub-node takes: `Own`, its nodes, the `Accessor`
/// and `Setter` views, or `DTO`, their values. `fn width<K: Kind>(pos: &Pos<K>) -> &K::Source<u32> { &pos.w }`
pub trait Kind: sealed::Sealed {
    /// A source node of `T`, as this kind holds it.
    type Source<T: NodeValue>: Send + Sync + 'static;
    /// A derived node of `T`, as this kind holds it.
    type Derived<T: NodeValue>: Send + Sync + 'static;
    /// A sub-node that is an accessor of `T`, as this kind holds it.
    type Accessor<T: NodeValue>: Send + Sync + 'static;
    /// A sub-graph of the named type `G`, already of this kind: `G` in every kind, named through `Kind`
    /// so that a derive bounds it (spec §4.3). `fn size<K: Kind>(pos: &Pos<K>) -> &K::Graph<pos::Size<K>>`
    type Graph<G: Send + Sync>: Send + Sync;
}

/// The kind of a named sub-graph that holds its nodes: `Pos` is `Pos<Own>`, whose views are
/// `Pos<Accessor>` and `Pos<Setter>` (spec §3.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Own {}

impl sealed::Sealed for Own {}

impl Kind for Own {
    type Source<T: NodeValue> = SourceNode<T>;
    type Derived<T: NodeValue> = DerivedNode<T>;
    type Accessor<T: NodeValue> = Accessor<T>;
    type Graph<G: Send + Sync> = G;
}

impl sealed::Sealed for Accessor {}

/// The read-only view: each source node is its `Accessor`, every other handle stays as it is.
impl Kind for Accessor {
    type Source<T: NodeValue> = Accessor<T>;
    type Derived<T: NodeValue> = DerivedNode<T>;
    type Accessor<T: NodeValue> = Accessor<T>;
    type Graph<G: Send + Sync> = G;
}

impl sealed::Sealed for Setter {}

/// The set-only view: each source node is its `Setter`, every other an `Unsettable`.
impl Kind for Setter {
    type Source<T: NodeValue> = Setter<T>;
    type Derived<T: NodeValue> = Unsettable<T>;
    type Accessor<T: NodeValue> = Unsettable<T>;
    type Graph<G: Send + Sync> = G;
}

/// The kind of a named sub-graph that holds its sub-nodes' values, not their nodes: `Pos<DTO>` has `x: u32`
/// where `Pos` has `x: SourceNode<u32>` (spec §3.3, §4.3).
#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DTO {}

impl sealed::Sealed for DTO {}

impl Kind for DTO {
    type Source<T: NodeValue> = T;
    type Derived<T: NodeValue> = T;
    type Accessor<T: NodeValue> = T;
    type Graph<G: Send + Sync> = G;
}

/// A host-node's handle whose value may be replaced by a function of the old one: a `SourceNode`.
#[doc(hidden)]
pub trait Update: Writable {
    /// `SourceNode::update`.
    #[track_caller]
    fn __lithia_update(&self, f: impl FnOnce(&Self::Value) -> Self::Value);
    /// `SourceNode::try_update`.
    #[track_caller]
    fn __lithia_try_update(&self, f: impl FnOnce(&Self::Value) -> Self::Value) -> Result<(), Ghosted>;
}

impl<K: NodeValue> Update for SourceNode<K> {
    #[track_caller]
    fn __lithia_update(&self, f: impl FnOnce(&K) -> K) {
        self.update(f);
    }

    #[track_caller]
    fn __lithia_try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        self.try_update(f)
    }
}

/// A host-node's handle whose value may be mutated in a copy: a `SourceNode` of a `Clone` value.
#[doc(hidden)]
pub trait Modify: Writable {
    /// `SourceNode::modify`.
    #[track_caller]
    fn __lithia_modify(&self, f: impl FnOnce(&mut Self::Value));
    /// `SourceNode::try_modify`.
    #[track_caller]
    fn __lithia_try_modify(&self, f: impl FnOnce(&mut Self::Value)) -> Result<(), Ghosted>;
}

impl<K: NodeValue + Clone> Modify for SourceNode<K> {
    #[track_caller]
    fn __lithia_modify(&self, f: impl FnOnce(&mut K)) {
        self.modify(f);
    }

    #[track_caller]
    fn __lithia_try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), Ghosted> {
        self.try_modify(f)
    }
}

/// A host-node's handle that can make its node live by its handles alone: a node, not a view (spec §10.2).
#[doc(hidden)]
pub trait Scope: Sized {
    /// `SourceNode::scoped` or `DerivedNode::scoped`.
    fn __lithia_scoped(self) -> Self;
}

impl<K: NodeValue> Scope for SourceNode<K> {
    fn __lithia_scoped(self) -> Self {
        self.scoped()
    }
}

impl<K: NodeValue> Scope for DerivedNode<K> {
    fn __lithia_scoped(self) -> Self {
        self.scoped()
    }
}

/// Clones `value` for a body, recorded as a capture its body only reads (spec §4.2).
#[doc(hidden)]
pub fn read_only_clone<T: Clone>(value: &T) -> T {
    crate::expand::capture::read_only(|| value.clone())
}

/// Stands for a sub-node's type a named site does not write, which `node!` reports at the sub-node.
#[doc(hidden)]
pub enum Untyped {}

/// A function pointer's output, through which stable Rust names `!`, the type of what never completes.
trait Output {
    /// The function's output.
    type Output;
}

impl<T> Output for fn() -> T {
    type Output = T;
}

/// `!`, the value of a body that never completes, such as one ending in `loop {}` or `panic!()`.
type Never = <fn() -> ! as Output>::Output;

/// The value a named sub-graph's body ends with where its host-node holds `()`: `()`, or none (spec §4.3).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a named sub-graph's host-node holds `()` unless its type is written: `|n|: T (…)`",
    label = "this value is not `()`",
    note = "write the host-node's type after its parameters, as `|n|: u32 (a, b) {{ … }}`, or end the body with `;`"
)]
pub trait UnitHost {}

#[diagnostic::do_not_recommend]
impl UnitHost for () {}

#[diagnostic::do_not_recommend]
impl UnitHost for Never {}

/// Checks the value a named sub-graph's body ends with, where its host-node holds `()` (spec §4.3).
#[doc(hidden)]
pub fn unit_host<T: UnitHost>(_: T) {}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use super::*;

    #[test]
    fn the_dto_kind_holds_each_role_as_its_value() {
        let held: [TypeId; 3] = [
            TypeId::of::<<DTO as Kind>::Source<u32>>(),
            TypeId::of::<<DTO as Kind>::Derived<u32>>(),
            TypeId::of::<<DTO as Kind>::Accessor<u32>>(),
        ];
        assert_eq!(held, [TypeId::of::<u32>(); 3]);
    }

    #[test]
    fn every_kind_holds_a_named_sub_graph_as_its_type() {
        let held: [TypeId; 4] = [
            TypeId::of::<<Own as Kind>::Graph<u32>>(),
            TypeId::of::<<Accessor as Kind>::Graph<u32>>(),
            TypeId::of::<<Setter as Kind>::Graph<u32>>(),
            TypeId::of::<<DTO as Kind>::Graph<u32>>(),
        ];
        assert_eq!(held, [TypeId::of::<u32>(); 4]);
    }
}
