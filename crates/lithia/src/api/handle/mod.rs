// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Node handles, views and the capability traits (spec §3.3).

pub(crate) mod changes;
pub(crate) mod node_of;
pub(crate) mod readers;
pub(crate) mod reference;

use std::fmt;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::changes::Changes;
use crate::api::handle::node_of::{NodeOf, PlainHostHandle, PlainNode, TraceableOrigin};
use crate::api::handle::readers::{ErrorReader, StateReader};
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::place::ValueLocation;
use crate::engine::lifetime::handles::{
    HandleAnchoring, add_outside, count_dropped_handle, count_new_handle, record_field, take_moved,
};
use crate::{DisposedError, NodeValue, Ref, SetError, Site};

/// Type-erased reference to a node, used by `node!` and the free functions: the node, the output named, and what
/// a dependency on it reads.
#[doc(hidden)]
#[derive(Clone)]
pub struct NodeHandle {
    pub(crate) node: NodeRef,
    /// The output named, if the handle is an output's.
    pub(crate) output_index: Option<u32>,
    pub(crate) part: HandlePart,
}

/// What a dependency reads of its node: its value, an output's if the handle names one, its state or its error
/// (spec §3.4, §7.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HandlePart {
    Value,
    State,
    Error,
}

impl NodeHandle {
    /// What it reads of its node.
    pub(crate) fn sub_node(&self) -> SubNode {
        match self.part {
            HandlePart::Value => SubNode::value_of(self.output_index),
            HandlePart::State => SubNode::state_of(self.output_index),
            HandlePart::Error => SubNode::error_of(self.output_index),
        }
    }

    /// The stamp of the last change of what it reads.
    pub(crate) fn held_stamp(&self) -> HeldStamp {
        HeldStamp(self.node.sub_node_stamp(self.sub_node()))
    }
}

/// When what a handle reads changed last, a sub-graph's the latest of its nodes'; none for a handle that reads nothing.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeldStamp(Stamp);

impl fmt::Debug for NodeHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeHandle({})", self.node.identity().id)
    }
}

pub(crate) mod sealed {
    /// Keeps the handle traits to lithia's own handles, views, readers and sub-graphs, named types included.
    #[doc(hidden)]
    pub trait Sealed {}
}

/// Read access, required of every dependency; implemented by every handle, view and sub-graph that reads, the readers
/// and `&T` of each. `fn show(n: &impl Readable<Value = u32>) { println!("{}", n.get()); }`
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be read: it is not `Readable`",
    label = "not `Readable`",
    note = "a dependency must be `Readable`: nodes, `Accessor`s and a node's `node.state()` or `node.error()` are; a \
            `Setter` is write-only, and being notified of changes would read it"
)]
pub trait Readable: sealed::Sealed + Send + Sync {
    /// The node's value type.
    type Value: NodeValue;
    /// Current value. Panics if the node is a ghost under `disposed: FAIL`.
    fn get(&self) -> Ref<Self::Value>;
    /// Current value, or `Err(DisposedError)` where the node's `disposed` option would make `get` panic.
    fn try_get(&self) -> Result<Ref<Self::Value>, DisposedError>;
    /// Stream of this node's values from now on; like `tokio::sync::watch`, it may skip values.
    fn changes(&self) -> Changes<Self::Value>;
    /// Calls `f` with the current value, borrowed, taking no reference; `f` may not write nodes. Panics like `get`.
    /// `let label: String = name.with(|name: &String| name.to_uppercase());`
    #[track_caller]
    fn with<R>(&self, f: impl FnOnce(&Self::Value) -> R) -> R
    where
        Self: Sized,
    {
        f(&self.get())
    }
    #[doc(hidden)]
    fn __lithia_node(&self) -> NodeHandle;
    /// Calls `each` with every node it reaches: itself, and the sub-nodes of a sub-graph, for `testing::settled`.
    #[doc(hidden)]
    fn __lithia_each_node(&self, each: &mut dyn FnMut(NodeHandle)) {
        each(self.__lithia_node());
    }
    #[doc(hidden)]
    fn __lithia_move_dep(&self, read_only: bool);
    /// Where the node was created, read without cloning a handle where the type can.
    #[doc(hidden)]
    fn __lithia_site(&self) -> &'static Site {
        let handle: NodeHandle = self.__lithia_node();
        handle.node.site_of(handle.output_index)
    }
}

impl<T: Readable + ?Sized> sealed::Sealed for &T {}

/// A reference reads as its handle does, so a body's captures, which it sees by reference, can be
/// dependencies of the nodes it creates.
#[diagnostic::do_not_recommend]
impl<T: Readable + ?Sized> Readable for &T {
    type Value = T::Value;
    #[track_caller]
    fn get(&self) -> Ref<T::Value> {
        (**self).get()
    }
    fn try_get(&self) -> Result<Ref<T::Value>, DisposedError> {
        (**self).try_get()
    }
    fn changes(&self) -> Changes<T::Value> {
        (**self).changes()
    }
    fn __lithia_node(&self) -> NodeHandle {
        (**self).__lithia_node()
    }
    fn __lithia_each_node(&self, each: &mut dyn FnMut(NodeHandle)) {
        (**self).__lithia_each_node(each)
    }
    /// A body that moves a reference moves no handle: the one it points to stays outside, an anchor.
    fn __lithia_move_dep(&self, _read_only: bool) {}
    fn __lithia_site(&self) -> &'static Site {
        (**self).__lithia_site()
    }
}

/// The node's identity, through any handle, view, reader, sub-graph or named type of it, `Setter` and `Unsettable`
/// too ([spec §3.3], [§5.1]). `fn same<A: Identified, B: Identified>(a: &A, b: &B) -> bool { a.id() == b.id() }`
///
/// [spec §3.3]: https://lilybw.com/lithia/spec/#33-nodes-and-views
/// [§5.1]: https://lilybw.com/lithia/spec/#51-identity-and-site
pub trait Identified: sealed::Sealed {
    /// The node's identity, the same through every handle and view of it; an output has its own.
    fn id(&self) -> NodeId {
        self.__lithia_node_id()
    }
    #[doc(hidden)]
    fn __lithia_node_id(&self) -> NodeId;
    /// Tells a source node's block apart from one that read an earlier value (spec §4.7).
    #[doc(hidden)]
    fn __lithia_held_stamp(&self) -> HeldStamp {
        HeldStamp::default()
    }
}

/// A readable node's state, error and site, for code generic over handles; implemented by every `Readable`, a
/// reader included ([spec §3.4]). `fn failed(n: &impl Metadata) -> bool { n.state().get() == State::Failed }`
///
/// [spec §3.4]: https://lilybw.com/lithia/spec/#34-state-and-error
pub trait Metadata: Readable {
    /// The node's state, as a reader that reruns a child only when it changes.
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    fn state(&self) -> StateReader;
    /// The node's error, its latest failure until its next success, as a reader as `state()` gives.
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    fn error(&self) -> ErrorReader;
    /// Where the node was created, with its name and node path; an output has its own, at the same call
    /// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    fn site(&self) -> &'static Site;
}

impl<T: Readable + ?Sized> Metadata for T {
    fn state(&self) -> StateReader {
        StateReader::of(self.__lithia_node())
    }

    fn error(&self) -> ErrorReader {
        ErrorReader::of(self.__lithia_node())
    }

    fn site(&self) -> &'static Site {
        self.__lithia_site()
    }
}

/// Write access; implemented by `SourceHandle`, `Setter`, and every sub-graph, named type and named view that holds
/// one of them. `fn reset(n: &impl Writable<Value = u32>) { n.set(0); }`
pub trait Writable: sealed::Sealed + Send + Sync {
    /// The node's value type.
    type Value: NodeValue;
    /// Replaces the value; every read sees it immediately. Panics on a ghost; does nothing on a node that has ended.
    fn set(&self, value: Self::Value);
    /// Like `set`, but hands the value back in `Err(SetError(value))` on a ghost or a node that has ended.
    fn try_set(&self, value: Self::Value) -> Result<(), SetError<Self::Value>>;
    /// Sets the value `future` gives once it is there; a later write drops it. Panics on a ghost or without a tokio
    /// runtime; does nothing on an ended node. `fn refresh(u: &impl Writable<Value = User>) { u.load(fetch_user(7)); }`
    fn load(&self, future: impl IntoFuture<Output = Self::Value, IntoFuture: Send + 'static>)
    where
        Self: Sized;
    /// Like `load`, but drops the future and returns `Err(DisposedError)` on a ghost or a node that has ended.
    fn try_load(
        &self,
        future: impl IntoFuture<Output = Self::Value, IntoFuture: Send + 'static>,
    ) -> Result<(), DisposedError>
    where
        Self: Sized;
}

/// May be passed to `lithia::reflow`; implemented by `SourceHandle`, `DerivedHandle`, `Setter`, and every `node`,
/// sub-graph, named type and named view that holds one of them.
pub trait Reflow: sealed::Sealed + Send + Sync {
    #[doc(hidden)]
    fn __lithia_reflow_node(&self) -> NodeHandle;
}

/// May be passed to `lithia::dispose`; implemented by `SourceHandle`, `DerivedHandle`, and every `node`, sub-graph and
/// named type that holds one of them.
pub trait Dispose: sealed::Sealed + Send + Sync {
    #[doc(hidden)]
    fn __lithia_dispose_node(&self) -> NodeHandle;
}

macro_rules! readable {
    ($ty:ident) => {
        impl<K: NodeValue> sealed::Sealed for $ty<K> {}

        // A node's own handle reads as its `node` does (spec §3.3).
        impl<K: NodeValue> Readable for $ty<K> {
            type Value = K;
            #[track_caller]
            fn get(&self) -> Ref<K> {
                self.node.inner.get()
            }
            fn try_get(&self) -> Result<Ref<K>, DisposedError> {
                self.node.inner.try_get()
            }
            fn changes(&self) -> Changes<K> {
                self.node.inner.changes()
            }
            #[track_caller]
            fn with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
                self.node.inner.with(f)
            }
            fn __lithia_node(&self) -> NodeHandle {
                self.node.inner.__lithia_node()
            }
            fn __lithia_move_dep(&self, read_only: bool) {
                self.node.inner.__lithia_move_dep(read_only)
            }
            fn __lithia_site(&self) -> &'static Site {
                self.node.inner.__lithia_site()
            }
        }

        impl<K: NodeValue> $ty<K> {
            /// Current value. Panics if the node is a ghost under `disposed: FAIL`.
            #[track_caller]
            pub fn get(&self) -> Ref<K> {
                self.node.inner.get()
            }

            /// Calls `f` with the current value, borrowed; `f` may not write nodes. Panics like `get`.
            #[track_caller]
            pub fn with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
                self.node.inner.with(f)
            }

            /// Current value, or `Err(DisposedError)` where the `disposed` option would make `get` panic.
            #[must_use = "a read has no effect; use the value or drop the call"]
            pub fn try_get(&self) -> Result<Ref<K>, DisposedError> {
                self.node.inner.try_get()
            }

            /// Stream of this node's values from now on: the current value first, then each change.
            #[must_use = "a stream does nothing unless polled"]
            pub fn changes(&self) -> Changes<K> {
                self.node.inner.changes()
            }
        }

        impl<K: NodeValue> Clone for $ty<K> {
            fn clone(&self) -> Self {
                let internal: HandleAnchoring =
                    HandleAnchoring::new(count_new_handle(self.place(), <$ty<K> as PlainHostHandle>::WRITES));
                $ty { node: NodeOf { inner: PlainNode::new(self.place().clone(), internal) } }
            }
        }

        impl<K: NodeValue> Drop for $ty<K> {
            fn drop(&mut self) {
                count_dropped_handle(self.place(), self.count(), PlainNode::<$ty<K>>::anchoring(self.place()));
            }
        }

        impl<K: NodeValue> $ty<K> {
            /// A new outside handle; anchors the node unless it is an `Accessor` to a plain source node.
            #[allow(dead_code)]
            pub(crate) fn outside(node: &ValueLocation<K>) -> Self {
                if PlainNode::<$ty<K>>::anchoring(node) {
                    add_outside(node, 1);
                }
                $ty { node: NodeOf { inner: PlainNode::new(node.clone(), HandleAnchoring::new(false)) } }
            }

            /// Clones the handle for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self {
                crate::expand::capture::read_only(|| self.clone())
            }

            /// Flags the handle a `move` body is about to take as internal.
            #[doc(hidden)]
            pub fn __lithia_move(&self) {
                self.node.inner.__lithia_move_dep(false)
            }

            /// Like `__lithia_move`, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_move_ro(&self) {
                self.node.inner.__lithia_move_dep(true)
            }

            /// A field path whose value is this handle.
            #[doc(hidden)]
            pub fn __lithia_is_handle(&self) -> bool {
                true
            }

            /// Records this handle's node as one a body reaching it by a field path may write.
            #[doc(hidden)]
            pub fn __lithia_field(&self) {
                record_field(self.place(), <$ty<K> as PlainHostHandle>::WRITES);
            }
        }

        impl<K: NodeValue> fmt::Debug for $ty<K> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                debug_node(f, stringify!($ty), self.place())
            }
        }

        /// Formats the value as `try_get` reads it, or the `DisposedError` where it returns one.
        /// `let count: SourceHandle<u32> = node!(3); assert_eq!(format!("{count:>3}"), "  3");`
        impl<K: NodeValue + fmt::Display> fmt::Display for $ty<K> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                // One read, as `try_get`'s: a ghost under `disposed: FAIL` formats, not panics (spec §3.3, §10.5).
                let read: Result<Ref<K>, DisposedError> = self.place().read();
                match read {
                    Ok(value) => fmt::Display::fmt(&*value, f),
                    Err(disposed) => fmt::Display::fmt(&disposed, f),
                }
            }
        }
    };
}

/// Handle to a node with no dependencies whose value is set directly; cheap to clone, `Send + Sync`.
/// `let count: SourceHandle<u32> = node!(0); count.set(3);`
#[non_exhaustive]
pub struct SourceHandle<K: NodeValue> {
    /// The node itself, the handle's reserved sub-node: its state, error, site, identity and value
    /// ([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
    pub node: NodeOf<SourceHandle<K>>,
}

/// Handle to a node whose body produces its value from its dependencies, an effect where the value is `()`.
/// `let doubled: DerivedHandle<u32> = node!(|count| count.get() * 2);`
#[non_exhaustive]
pub struct DerivedHandle<K: NodeValue> {
    /// The node itself, the handle's reserved sub-node: its state, error, site, identity and value
    /// ([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
    pub node: NodeOf<DerivedHandle<K>>,
}

/// Read-only view of a node, as a named sub-graph's `PosAccessor` is of its nodes.
/// `let reader: Accessor<u32> = count.accessor(); let view: PosAccessor = pos.accessor();`
#[non_exhaustive]
pub struct Accessor<K: NodeValue> {
    /// The node itself, the handle's reserved sub-node: its state, error, site, identity and value
    /// ([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
    pub node: NodeOf<Accessor<K>>,
}

/// Write-only view of a source node, without `Display`, as a named sub-graph's `PosSetter` is of its nodes.
/// `let writer: Setter<u32> = count.setter(); let view: PosSetter = pos.setter();`
pub struct Setter<K: NodeValue> {
    pub(crate) place: ValueLocation<K>,
    pub(crate) count: HandleAnchoring,
}

macro_rules! leaf_handle {
    ($($ty:ident: $writes:expr),+) => {$(
        impl<K: NodeValue> TraceableOrigin for $ty<K> {
            type Inner = PlainNode<$ty<K>>;
        }

        impl<K: NodeValue> PlainHostHandle for $ty<K> {
            type Value = K;
            const WRITES: bool = $writes;
        }

        impl<K: NodeValue> $ty<K> {
            /// Where the value lives.
            pub(crate) fn place(&self) -> &ValueLocation<K> {
                &self.node.inner.place
            }

            /// How the handle counts.
            fn count(&self) -> &HandleAnchoring {
                &self.node.inner.count
            }

            /// The node's identity, the same through every handle and view of it; an output has its own ([spec §5.1]).
            /// `assert_eq!(count.accessor().id(), count.id());`
            ///
            /// [spec §5.1]: https://lilybw.com/lithia/spec/#51-identity-and-site
            pub fn id(&self) -> NodeId {
                self.place().id()
            }
        }

        /// A change detector compares by `id()`, so two outputs of one host-node are two inputs
        /// ([spec §4.7](https://lilybw.com/lithia/spec/#47-keyed-creation)).
        impl<K: NodeValue> Identified for $ty<K> {
            fn __lithia_node_id(&self) -> NodeId {
                self.place().id()
            }
            fn __lithia_held_stamp(&self) -> HeldStamp {
                self.place().handle().held_stamp()
            }
        }
    )+};
}

leaf_handle!(SourceHandle: true, DerivedHandle: true, Accessor: false);

impl<K: NodeValue> Setter<K> {
    /// Where the value lives.
    pub(crate) fn place(&self) -> &ValueLocation<K> {
        &self.place
    }

    /// How the handle counts.
    fn count(&self) -> &HandleAnchoring {
        &self.count
    }
}

/// Formats a handle as its `Debug` shows it: by its node's id, creator, state and site, never its value.
pub(crate) fn debug_node<K: NodeValue>(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    place: &ValueLocation<K>,
) -> fmt::Result {
    f.debug_struct(name)
        .field("id", &place.id())
        .field("creator", &place.as_node().lifetime().creator())
        .field("state", &place.handle().state())
        .field("site", &format_args!("{}", place.site()))
        .finish()
}

impl<K: NodeValue> Setter<K> {
    /// The node's identity, the same through every handle and view of it ([spec §5.1]).
    /// `assert_eq!(count.setter().id(), count.id());`
    ///
    /// [spec §5.1]: https://lilybw.com/lithia/spec/#51-identity-and-site
    pub fn id(&self) -> NodeId {
        self.place().id()
    }
}

impl<K: NodeValue> Identified for Setter<K> {
    fn __lithia_node_id(&self) -> NodeId {
        self.place().id()
    }
}

readable!(SourceHandle);
readable!(DerivedHandle);
readable!(Accessor);

impl<K: NodeValue> sealed::Sealed for Setter<K> {}

impl<K: NodeValue> Clone for Setter<K> {
    fn clone(&self) -> Self {
        Setter { count: HandleAnchoring::new(count_new_handle(self.place(), true)), place: self.place().clone() }
    }
}

impl<K: NodeValue> Drop for Setter<K> {
    fn drop(&mut self) {
        count_dropped_handle(self.place(), self.count(), true);
    }
}

impl<K: NodeValue> Setter<K> {
    /// Clones the handle for a body; a `Setter` always writes.
    #[doc(hidden)]
    pub fn __lithia_capture_ro(&self) -> Self {
        self.clone()
    }

    /// Flags the handle a `move` body is about to take as internal.
    #[doc(hidden)]
    pub fn __lithia_move(&self) {
        take_moved(self.place(), self.count(), true, true);
    }

    /// Like `__lithia_move`; a `Setter` always writes.
    #[doc(hidden)]
    pub fn __lithia_move_ro(&self) {
        self.__lithia_move()
    }

    /// A field path whose value is this handle.
    #[doc(hidden)]
    pub fn __lithia_is_handle(&self) -> bool {
        true
    }

    /// Records this handle's node as one a body reaching it by a field path may write.
    #[doc(hidden)]
    pub fn __lithia_field(&self) {
        record_field(self.place(), true);
    }
}

impl<K: NodeValue> fmt::Debug for Setter<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Setter")
            .field("id", &self.place().id())
            .field("site", &format_args!("{}", self.place().site()))
            .finish()
    }
}

/// Replaces the value at `place`, panicking on a ghost: `set` of every handle that writes.
#[track_caller]
pub(crate) fn set_at<K: NodeValue>(place: &ValueLocation<K>, value: K) {
    if place.write(false, move |_: &K| value).is_err() {
        place.panic_if_ghost();
    }
}

/// Replaces the value at `place`, or hands it back on a ghost: `try_set` of every handle that writes.
#[track_caller]
pub(crate) fn try_set_at<K: NodeValue>(place: &ValueLocation<K>, value: K) -> Result<(), SetError<K>> {
    // A write fails before it computes the new value, so a rejected value is still here.
    let mut held: Option<K> = Some(value);
    let written: Result<(), DisposedError> =
        place.write(false, |_: &K| -> K { held.take().expect("a write computes its value once") });
    written.map_err(|_: DisposedError| SetError(held.take().expect("a rejected write keeps its value")))
}

/// Loads what `future` gives into the value at `place`, panicking on a ghost: `load` of every handle that writes.
#[track_caller]
pub(crate) fn load_at<K: NodeValue>(
    place: &ValueLocation<K>,
    future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>,
) {
    if try_load_at(place, future).is_err() {
        place.panic_if_ghost();
    }
}

/// Loads what `future` gives into the value at `place`, unless it is a ghost: `try_load` of every handle that writes.
#[track_caller]
pub(crate) fn try_load_at<K: NodeValue>(
    place: &ValueLocation<K>,
    future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>,
) -> Result<(), DisposedError> {
    place.load(crate::engine::graph::load::once_there(future.into_future()))
}

macro_rules! writable {
    ($ty:ident) => {
        impl<K: NodeValue> Writable for $ty<K> {
            type Value = K;
            #[track_caller]
            fn set(&self, value: K) {
                set_at(self.place(), value)
            }
            #[track_caller]
            fn try_set(&self, value: K) -> Result<(), SetError<K>> {
                try_set_at(self.place(), value)
            }
            #[track_caller]
            fn load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) {
                load_at(self.place(), future)
            }
            #[track_caller]
            fn try_load(
                &self,
                future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>,
            ) -> Result<(), DisposedError> {
                try_load_at(self.place(), future)
            }
        }

        impl<K: NodeValue> $ty<K> {
            /// Replaces the value; every read sees it immediately. Panics on a ghost; does nothing on an ended node.
            #[track_caller]
            pub fn set(&self, value: K) {
                set_at(self.place(), value)
            }

            /// Like `set`, but hands the value back in `Err(SetError(value))` on a ghost or an ended node.
            #[track_caller]
            pub fn try_set(&self, value: K) -> Result<(), SetError<K>> {
                try_set_at(self.place(), value)
            }

            /// Sets the value `future` gives once it is there; a later write drops it. Panics on a ghost or without a
            /// tokio runtime; does nothing on a node that has ended. `user.load(fetch_user(7));`
            #[track_caller]
            pub fn load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) {
                load_at(self.place(), future)
            }

            /// Like `load`, but drops the future and returns `Err(DisposedError)` on a ghost or a node that has ended.
            /// `if user.try_load(fetch_user(7)).is_err() { return; }`
            #[track_caller]
            pub fn try_load(
                &self,
                future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>,
            ) -> Result<(), DisposedError> {
                try_load_at(self.place(), future)
            }
        }
    };
}

writable!(SourceHandle);
writable!(Setter);

impl<K: NodeValue> SourceHandle<K> {
    /// Replaces the value with `f(&old)` under the node's write lock. Panics on a ghost; does nothing on an ended node.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&K) -> K) {
        if self.try_update(f).is_err() {
            self.place().panic_if_ghost();
        }
    }

    /// Like `update`, but returns `Err(DisposedError)` on a ghost or a node that has ended.
    #[track_caller]
    pub fn try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), DisposedError> {
        self.place().write(true, f)
    }

    /// Mutates a copy of the value in place and publishes it, as `update` does; requires `K: Clone` only here.
    /// `history.modify(|v: &mut Vec<u32>| v.push(1));`
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut K))
    where
        K: Clone,
    {
        if self.try_modify(f).is_err() {
            self.place().panic_if_ghost();
        }
    }

    /// Like `modify`, but returns `Err(DisposedError)` on a ghost or a node that has ended.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), DisposedError>
    where
        K: Clone,
    {
        self.place().write(true, move |old: &K| {
            let mut copy: K = old.clone();
            f(&mut copy);
            copy
        })
    }

    /// Read-only view of this node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K> {
        Accessor::outside(self.place())
    }

    /// Write-only view of this node.
    #[must_use = "a setter dropped at once anchors and lets go of the node for nothing"]
    pub fn setter(&self) -> Setter<K> {
        add_outside(self.place(), 1);
        Setter { place: self.place().clone(), count: HandleAnchoring::new(false) }
    }

    /// Lets this node live by its handles alone, and those of nodes that read it; what hangs off it stops with it
    /// ([spec §10.2]). Marks the node for every holder, for good. `let input: SourceHandle<Req> = node!(req).scoped();`
    ///
    /// [spec §10.2]: https://lilybw.com/lithia/spec/#102-keeping-effects-alive-and-stopping-them-early
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        crate::engine::lifetime::support::edges::mark_scoped(&self.place().handle());
        self
    }
}

impl<K: NodeValue> DerivedHandle<K> {
    /// Read-only view of this node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K> {
        Accessor::outside(self.place())
    }

    /// Lets this node live by its handles alone, and those of nodes that read it ([spec §10.2]), for every holder
    /// and for good. `let price: DerivedHandle<f64> = node!(|input| calc(&input.get())).scoped();`
    ///
    /// [spec §10.2]: https://lilybw.com/lithia/spec/#102-keeping-effects-alive-and-stopping-them-early
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        crate::engine::lifetime::support::edges::mark_scoped(&self.place().handle());
        self
    }
}

// A view from the handle that grants it, by value or by reference, as its `accessor()` or `setter()` makes
// it (spec §3.3). Written out, so a compile error lists them as they are.
impl<K: NodeValue> From<SourceHandle<K>> for Accessor<K> {
    fn from(node: SourceHandle<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<&SourceHandle<K>> for Accessor<K> {
    fn from(node: &SourceHandle<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<DerivedHandle<K>> for Accessor<K> {
    fn from(node: DerivedHandle<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<&DerivedHandle<K>> for Accessor<K> {
    fn from(node: &DerivedHandle<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<SourceHandle<K>> for Setter<K> {
    fn from(node: SourceHandle<K>) -> Setter<K> {
        node.setter()
    }
}

impl<K: NodeValue> From<&SourceHandle<K>> for Setter<K> {
    fn from(node: &SourceHandle<K>) -> Setter<K> {
        node.setter()
    }
}

macro_rules! capability {
    ($trait:ident, $method:ident, $($ty:ident),+) => {
        $(
            impl<K: NodeValue> $trait for $ty<K> {
                fn $method(&self) -> NodeHandle {
                    self.place().handle()
                }
            }
        )+
    };
}

capability!(Reflow, __lithia_reflow_node, SourceHandle, DerivedHandle, Setter);
capability!(Dispose, __lithia_dispose_node, SourceHandle, DerivedHandle);
