// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What linbo reaches of lithia: the hook through which it reaches a named type's `pub` subtles, each by its path, its
//! role and its handle in the view visited (spec §4.3; §7.6, Access). Not lithia's API: renamed whenever it changes.

use crate::api::handle::{Accessor, DerivedHandle, Setter, SourceHandle};
use crate::api::sub_graph::Unsettable;
use crate::api::value::NodeValue;

/// A subtle's role in its named type: the handle its own view holds it by, whatever the view visited holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubtleRole {
    /// A source node's handle, `SourceHandle<T>` in the type itself.
    Source,
    /// A derived node's handle, `DerivedHandle<T>`.
    Derived,
    /// An accessor, `Accessor<T>`.
    Accessor,
}

/// What visits a named type's `pub` subtles: one method per handle a view holds, each given the subtle's path of
/// names from the type down, `["size", "w"]`, its role, and its handle; each does nothing unless written.
pub trait SubtleVisitor {
    /// A subtle the view holds as a `SourceHandle`.
    fn source<T: NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, node: &SourceHandle<T>) {
        let _ = (path, role, node);
    }

    /// A subtle the view holds as a `DerivedHandle`.
    fn derived<T: NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, node: &DerivedHandle<T>) {
        let _ = (path, role, node);
    }

    /// A subtle the view holds as an `Accessor`: an accessor, or in the read-only view a source node.
    fn accessor<T: NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, node: &Accessor<T>) {
        let _ = (path, role, node);
    }

    /// A subtle the set-only view holds as a `Setter`, a source node.
    fn setter<T: NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, node: &Setter<T>) {
        let _ = (path, role, node);
    }

    /// A subtle the set-only view holds as an `Unsettable`, a derived node or an accessor.
    fn unsettable<T: NodeValue>(&mut self, path: &[&'static str], role: SubtleRole, node: &Unsettable<T>) {
        let _ = (path, role, node);
    }
}

/// A handle a view holds a subtle by, which shows it to the visitor's method for its kind.
pub trait SubtleHandle {
    /// Shows this handle, the subtle at `path` of `role`, to `visitor`.
    fn visit_handle<V: SubtleVisitor>(&self, path: &[&'static str], role: SubtleRole, visitor: &mut V);
}

impl<T: NodeValue> SubtleHandle for SourceHandle<T> {
    fn visit_handle<V: SubtleVisitor>(&self, path: &[&'static str], role: SubtleRole, visitor: &mut V) {
        visitor.source(path, role, self);
    }
}

impl<T: NodeValue> SubtleHandle for DerivedHandle<T> {
    fn visit_handle<V: SubtleVisitor>(&self, path: &[&'static str], role: SubtleRole, visitor: &mut V) {
        visitor.derived(path, role, self);
    }
}

impl<T: NodeValue> SubtleHandle for Accessor<T> {
    fn visit_handle<V: SubtleVisitor>(&self, path: &[&'static str], role: SubtleRole, visitor: &mut V) {
        visitor.accessor(path, role, self);
    }
}

impl<T: NodeValue> SubtleHandle for Setter<T> {
    fn visit_handle<V: SubtleVisitor>(&self, path: &[&'static str], role: SubtleRole, visitor: &mut V) {
        visitor.setter(path, role, self);
    }
}

impl<T: NodeValue> SubtleHandle for Unsettable<T> {
    fn visit_handle<V: SubtleVisitor>(&self, path: &[&'static str], role: SubtleRole, visitor: &mut V) {
        visitor.unsettable(path, role, self);
    }
}

/// A named type's view of handles, which shows each of its `pub` subtles to a visitor, those of its `pub` nested
/// sub-graphs under their field's name; `types!()` implements it where lithia is built with `linbo-access` (spec §4.3).
pub trait Subtles {
    /// Shows each `pub` subtle to `visitor`, its path `path` followed by its own names.
    fn visit_subtles_at<V: SubtleVisitor>(&self, path: &mut Vec<&'static str>, visitor: &mut V);

    /// Shows each `pub` subtle to `visitor`, by its path from this type down.
    fn visit_subtles<V: SubtleVisitor>(&self, visitor: &mut V) {
        self.visit_subtles_at(&mut Vec::new(), visitor);
    }
}
