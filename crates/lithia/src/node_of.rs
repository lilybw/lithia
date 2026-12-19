// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A handle's reserved sub-node `node`: the node it stands for, with its site and own value (spec §3.3).

use std::fmt;

use crate::handles::{Accessor, DerivedNode, HandleCount, Readable, SourceNode, Writable};
use crate::place::Place;
use crate::{NodeValue, Ref, Site};

/// The node a handle of type `T` stands for, its reserved sub-node `node`: a host-node's for a sub-graph.
/// `let count: SourceNode<u32> = node!(3); count.node.set(4); assert_eq!(*count.node.get(), 4);`
pub struct NodeOf<T: HasNode> {
    pub(crate) inner: T::Inner,
}

/// What a handle's `node` holds: a node's handle its own place and count, any other its host-node's handle.
#[doc(hidden)]
pub trait HasNode {
    /// What `NodeOf<Self>` holds.
    type Inner;
}

/// A node's handle's own state: where the value lives, and how the handle counts (spec §4.2, §10.1).
#[doc(hidden)]
pub struct Leaf<K: NodeValue> {
    pub(crate) place: Place<K>,
    pub(crate) internal: HandleCount,
}

impl<K: NodeValue> Leaf<K> {
    pub(crate) fn new(place: Place<K>, internal: HandleCount) -> Leaf<K> {
        Leaf { place, internal }
    }
}

impl<T: HasNode> NodeOf<T> {
    /// The `node` of a handle that holds `inner`; only lithia's expansions build one.
    #[doc(hidden)]
    pub fn __lithia_new(inner: T::Inner) -> NodeOf<T> {
        NodeOf { inner }
    }

    /// What it holds: the host-node's handle, for a sub-graph or a named type.
    #[doc(hidden)]
    pub fn __lithia_inner(&self) -> &T::Inner {
        &self.inner
    }

    /// What it holds, taken out: the host-node's handle, for a named type.
    #[doc(hidden)]
    pub fn __lithia_into(self) -> T::Inner {
        self.inner
    }
}

// What the crate's own tests reach of a handle's node.
#[cfg(test)]
impl<K: NodeValue, T: HasNode<Inner = Leaf<K>>> NodeOf<T> {
    /// The header of the node that schedules it: the node, or an output's host-node.
    pub(crate) fn header(&self) -> &crate::graph::node::Header {
        self.inner.place.header()
    }

    /// That node, type-erased.
    pub(crate) fn erased(&self) -> crate::graph::node::NodeRef {
        self.inner.place.erased()
    }

    /// The node itself, for a handle to a node's own value.
    pub(crate) fn typed(&self) -> Option<&crate::graph::node::TypedNodeRef<K>> {
        self.inner.place.typed()
    }
}

macro_rules! leaf_reads {
    ($($ty:ident),+) => {$(
        impl<K: NodeValue> NodeOf<$ty<K>> {
            /// Where the node was created; an output's is its host-node's (spec §4.3).
            /// `eprintln!("made at {}", count.node.site());`
            pub fn site(&self) -> &'static Site {
                self.inner.place.header().site
            }

            /// The node's current value. Panics if it is a ghost under `disposed: FAIL`.
            #[track_caller]
            pub fn get(&self) -> Ref<K> {
                self.inner.place.read_or_panic()
            }
        }
    )+};
}

leaf_reads!(SourceNode, DerivedNode, Accessor);

impl<K: NodeValue> NodeOf<SourceNode<K>> {
    /// Replaces the node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: K) {
        if self.inner.place.write(false, move |_: &K| value).is_err() {
            self.inner.place.ghost_write_panic();
        }
    }
}

// A sub-graph's or a named type's `node` is its host-node, which reads and writes as its handle does (spec §3.7).
impl<T: HasNode> NodeOf<T>
where
    T::Inner: Readable,
{
    /// Where the host-node was created (spec §4.3).
    pub fn site(&self) -> &'static Site {
        Readable::__lithia_node(&self.inner).0.header().site
    }

    /// The host-node's current value. Panics if it is a ghost under `disposed: FAIL`.
    #[track_caller]
    pub fn get(&self) -> Ref<<T::Inner as Readable>::Value> {
        Readable::get(&self.inner)
    }
}

impl<T: HasNode> NodeOf<T>
where
    T::Inner: Writable,
{
    /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
    #[track_caller]
    pub fn set(&self, value: <T::Inner as Writable>::Value) {
        Writable::set(&self.inner, value);
    }
}

impl<K: NodeValue> fmt::Debug for Leaf<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        crate::handles::debug_node(f, "NodeOf", &self.place)
    }
}

/// Formats as the handle it holds does: by the node's id, creator, state and site, never its value.
impl<T: HasNode> fmt::Debug for NodeOf<T>
where
    T::Inner: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.inner, f)
    }
}
