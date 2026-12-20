// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Node handles, views and the capability traits (spec §3.3).

pub(crate) mod changes;
pub(crate) mod node_of;
pub(crate) mod readers;
pub(crate) mod reference;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::handle::changes::Changes;
use crate::api::handle::node_of::{HasNode, Leaf, NodeOf};
use crate::engine::context::{self, ClosureGuard};
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{Commit, Displaced, Header, Kind, Node, NodeRef};
use crate::engine::protocol::batch::{self, ClosureCreations};
use crate::engine::protocol::write::Place;
use crate::engine::sync::MutexGuard;
use crate::expand::capture::SharedLease;
use crate::{Ghosted, NodeValue, Ref, Rejected, State, engine::diag, engine::protocol};

/// Type-erased reference to a node, used by `node!` and the free functions: the node, the output named, and what
/// a dependency on it reads.
#[doc(hidden)]
#[derive(Clone)]
pub struct NodeHandle(pub(crate) NodeRef, pub(crate) Option<u32>, pub(crate) Part);

/// What a dependency reads of its node: its value, an output's if the handle names one, its state or its error
/// (spec §3.4, §7.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Value,
    State,
    Error,
}

impl fmt::Debug for NodeHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeHandle({})", self.0.header().id)
    }
}

pub(crate) mod sealed {
    /// Keeps the capability traits to lithia's handles, sub-graphs and the types `node!` names.
    #[doc(hidden)]
    pub trait Sealed {}
}

/// Read access, required of every dependency; implemented by the nodes, `Accessor`, and a node's state and error readers.
/// `fn show(n: &impl Readable<Value = u32>) { println!("{}", n.get()); }`
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be read, so it cannot be a dependency",
    label = "not `Readable`",
    note = "dependencies are nodes, `Accessor`s and a node's `node.state()` or `node.error()`; a `Setter` is \
            write-only, and being notified of changes would read it"
)]
pub trait Readable: sealed::Sealed + Send + Sync {
    /// The node's value type.
    type Value: NodeValue;
    /// Current value. Panics if the node is a ghost under `disposed: FAIL`.
    fn get(&self) -> Ref<Self::Value>;
    /// Current value, or `Err(Ghosted)` where the node's `disposed` option would make `get` panic.
    fn try_get(&self) -> Result<Ref<Self::Value>, Ghosted>;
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
    #[doc(hidden)]
    fn __lithia_move_dep(&self, read_only: bool);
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
    fn try_get(&self) -> Result<Ref<T::Value>, Ghosted> {
        (**self).try_get()
    }
    fn changes(&self) -> Changes<T::Value> {
        (**self).changes()
    }
    fn __lithia_node(&self) -> NodeHandle {
        (**self).__lithia_node()
    }
    /// A body that moves a reference moves no handle: the one it points to stays outside, an anchor.
    fn __lithia_move_dep(&self, _read_only: bool) {}
}

/// Write access; implemented by `SourceNode` and `Setter`.
/// `fn reset(n: &impl Writable<Value = u32>) { n.set(0); }`
pub trait Writable: sealed::Sealed + Send + Sync {
    /// The node's value type.
    type Value: NodeValue;
    /// Replaces the value; every read sees it immediately. Panics on a ghost.
    fn set(&self, value: Self::Value);
    /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
    fn try_set(&self, value: Self::Value) -> Result<(), Rejected<Self::Value>>;
}

/// May be passed to `lithia::reflow`; implemented by `SourceNode`, `DerivedNode` and `Setter`.
pub trait Reflow: sealed::Sealed + Send + Sync {
    #[doc(hidden)]
    fn __lithia_reflow_node(&self) -> NodeHandle;
}

/// May be passed to `lithia::dispose`; implemented by `SourceNode` and `DerivedNode`.
pub trait Dispose: sealed::Sealed + Send + Sync {
    #[doc(hidden)]
    fn __lithia_dispose_node(&self) -> NodeHandle;
}

impl<K: NodeValue> Node<K> {
    /// Current value, honouring the `disposed` option (spec §10.5).
    #[inline]
    pub(crate) fn read(&self) -> Result<Ref<K>, Ghosted> {
        let header: &Header = &self.header;
        if header.is_ghost() {
            if header.shape.ghost_fails() {
                return Err(Ghosted);
            }
            diag::ghost_read(header.site, header.shape.disposed);
        }
        self.value.load().ok_or(Ghosted)
    }

    /// Calls `f` with the current value, borrowed, under a closure guard, so it cannot write.
    #[track_caller]
    pub(crate) fn read_with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
        let header: &Header = &self.header;
        if header.is_ghost() {
            if header.shape.ghost_fails() {
                panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", header.site);
            }
            diag::ghost_read(header.site, header.shape.disposed);
        }
        let read: R = {
            let _guard: ClosureGuard = ClosureGuard::enter();
            self.value.with(|value: Option<&K>| match value {
                Some(value) => f(value),
                None => panic!("lithia: read of a disposed node under `disposed: FAIL` ({})", header.site),
            })
        };
        // What the closure let go of drops once the value is no longer borrowed (spec §10.3).
        crate::engine::lifetime::drops::run_gathered();
        read
    }

    /// Applies a write to a source node: a run whose only item is the new value (spec §6.1).
    #[track_caller]
    pub(crate) fn write(self: &Arc<Self>, guarded: bool, compute: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        let header: &Header = &self.header;
        if context::begin_write(header.id, "a lithia write") {
            // A cut writer's rerun: it wrote this node already in the epoch it was cut in.
            return if header.is_ghost() { Err(Ghosted) } else { Ok(()) };
        }
        let _creations: ClosureCreations = ClosureCreations::new();
        let mut displaced: Displaced<K> = Displaced::default();
        let change: Option<(Stamp, SubNodeSet)> = {
            let _write: MutexGuard<'_, ()> = header.write.lock();
            if header.is_ghost() {
                return Err(Ghosted);
            }
            let Some(current) = self.value.load() else {
                return Err(Ghosted);
            };
            let next: K = if guarded {
                let _guard: ClosureGuard = ClosureGuard::enter();
                compute(&current)
            } else {
                compute(&current)
            };
            // The comparator's operand; the commit lets go of it, so it may reuse the value's allocation.
            let equals: Option<crate::api::options::Equals<K>> = self.comparator();
            self.commit(Some(current), next, Commit::Write, equals.as_ref(), &mut displaced)
        };
        displaced.release(header.runtime.as_ref());
        if let Some((stamp, sub_nodes)) = change {
            let erased: NodeRef = self.clone();
            // A plain source node is never framed or seeded, so it never has a run to stop; a
            // host-node's body is never stopped by a write (spec §3.7 rule 4).
            if header.kind != Kind::Source && header.outputs().is_empty() {
                protocol::kill_run(&erased);
            }
            batch::record_write(&erased, stamp, sub_nodes);
        }
        Ok(())
    }
}

macro_rules! readable {
    ($ty:ident) => {
        impl<K: NodeValue> sealed::Sealed for $ty<K> {}

        impl<K: NodeValue> Readable for $ty<K> {
            type Value = K;
            #[track_caller]
            fn get(&self) -> Ref<K> {
                self.place().read_or_panic()
            }
            fn try_get(&self) -> Result<Ref<K>, Ghosted> {
                self.place().read()
            }
            fn changes(&self) -> Changes<K> {
                self.place().changes()
            }
            #[track_caller]
            fn with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
                self.place().read_with(f)
            }
            fn __lithia_node(&self) -> NodeHandle {
                self.place().handle()
            }
            fn __lithia_move_dep(&self, read_only: bool) {
                if read_only { self.__lithia_move_ro() } else { self.__lithia_move() }
            }
        }

        impl<K: NodeValue> $ty<K> {
            /// Current value. Panics if the node is a ghost under `disposed: FAIL`.
            #[track_caller]
            pub fn get(&self) -> Ref<K> {
                self.place().read_or_panic()
            }

            /// Calls `f` with the current value, borrowed; `f` may not write nodes. Panics like `get`.
            #[track_caller]
            pub fn with<R>(&self, f: impl FnOnce(&K) -> R) -> R {
                self.place().read_with(f)
            }

            /// Current value, or `Err(Ghosted)` where the `disposed` option would make `get` panic.
            #[must_use = "a read has no effect; use the value or drop the call"]
            pub fn try_get(&self) -> Result<Ref<K>, Ghosted> {
                self.place().read()
            }

            /// Stream of this node's values from now on: the current value first, then each change.
            #[must_use = "a stream does nothing unless polled"]
            pub fn changes(&self) -> Changes<K> {
                self.place().changes()
            }
        }

        impl<K: NodeValue> Clone for $ty<K> {
            fn clone(&self) -> Self {
                let internal: HandleCount = HandleCount::new(new_ref(self.place(), $ty::<K>::writes()));
                $ty { node: NodeOf { inner: Leaf::new(self.place().clone(), internal) } }
            }
        }

        impl<K: NodeValue> Drop for $ty<K> {
            fn drop(&mut self) {
                drop_ref(self.place(), self.count(), $ty::<K>::anchoring(self.place()));
            }
        }

        impl<K: NodeValue> $ty<K> {
            /// A new outside handle; anchors the node unless it is an `Accessor` to a plain source node.
            #[allow(dead_code)]
            pub(crate) fn outside(node: &Place<K>) -> Self {
                if $ty::<K>::anchoring(node) {
                    crate::engine::lifetime::support::add_anchors(node.header(), 1, || node.erased());
                }
                $ty { node: NodeOf { inner: Leaf::new(node.clone(), HandleCount::new(false)) } }
            }

            /// Clones the handle for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self {
                crate::expand::capture::read_only(|| self.clone())
            }

            /// Flags the handle a `move` body is about to take as internal.
            #[doc(hidden)]
            pub fn __lithia_move(&self) {
                take_moved(self.place(), self.count(), $ty::<K>::writes(), $ty::<K>::anchoring(self.place()));
            }

            /// Like `__lithia_move`, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_move_ro(&self) {
                crate::expand::capture::read_only(|| self.__lithia_move())
            }

            /// A field path whose value is this handle.
            #[doc(hidden)]
            pub fn __lithia_is_handle(&self) -> bool {
                true
            }

            /// Records this handle's node as one a body reaching it by a field path may write.
            #[doc(hidden)]
            pub fn __lithia_field(&self) {
                record_field(self.place(), $ty::<K>::writes());
            }
        }

        impl<K: NodeValue> fmt::Debug for $ty<K> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                debug_node(f, stringify!($ty), self.place())
            }
        }

        /// Formats the value as `try_get` reads it, or the `Ghosted` error where it returns one.
        /// `let count: SourceNode<u32> = node!(3); assert_eq!(format!("{count:>3}"), "  3");`
        impl<K: NodeValue + fmt::Display> fmt::Display for $ty<K> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                // One read, as `try_get`'s: a ghost under `disposed: FAIL` formats, not panics (spec §3.3, §10.5).
                let read: Result<Ref<K>, Ghosted> = self.place().read();
                match read {
                    Ok(value) => fmt::Display::fmt(&*value, f),
                    Err(ghosted) => fmt::Display::fmt(&ghosted, f),
                }
            }
        }
    };
}

/// Node with no dependencies whose value is set directly; cheap to clone, `Send + Sync`.
/// `let count: SourceNode<u32> = node!(0); count.set(3);`
pub struct SourceNode<K: NodeValue> {
    /// The node itself, the handle's reserved sub-node: its state, error, site, identity and value (spec §3.3).
    pub node: NodeOf<SourceNode<K>>,
}

/// Node whose body produces its value from its dependencies; `DerivedNode<()>` is an effect.
/// `let doubled: DerivedNode<u32> = node!(|count| count.get() * 2);`
pub struct DerivedNode<K: NodeValue> {
    /// The node itself, the handle's reserved sub-node: its state, error, site, identity and value (spec §3.3).
    pub node: NodeOf<DerivedNode<K>>,
}

/// Read-only view of a node, as a named sub-graph's `PosAccessor` is of its nodes.
/// `let reader: Accessor<u32> = count.accessor(); let view: PosAccessor = pos.accessor();`
pub struct Accessor<K: NodeValue> {
    /// The node itself, the handle's reserved sub-node: its state, error, site, identity and value (spec §3.3).
    pub node: NodeOf<Accessor<K>>,
}

/// Write-only view of a source node, without `Display`, as a named sub-graph's `PosSetter` is of its nodes.
/// `let writer: Setter<u32> = count.setter(); let view: PosSetter = pos.setter();`
pub struct Setter<K: NodeValue> {
    pub(crate) place: Place<K>,
    pub(crate) internal: HandleCount,
}

macro_rules! leaf_handle {
    ($($ty:ident),+) => {$(
        impl<K: NodeValue> HasNode for $ty<K> {
            type Inner = Leaf<K>;
        }

        impl<K: NodeValue> $ty<K> {
            /// Where the value lives.
            pub(crate) fn place(&self) -> &Place<K> {
                &self.node.inner.place
            }

            /// How the handle counts.
            fn count(&self) -> &HandleCount {
                &self.node.inner.internal
            }
        }
    )+};
}

leaf_handle!(SourceNode, DerivedNode, Accessor);

impl<K: NodeValue> Setter<K> {
    /// Where the value lives.
    pub(crate) fn place(&self) -> &Place<K> {
        &self.place
    }

    /// How the handle counts.
    fn count(&self) -> &HandleCount {
        &self.internal
    }
}

/// Formats a handle as its `Debug` shows it: by its node's id, creator, state and site, never its value.
pub(crate) fn debug_node<K: NodeValue>(f: &mut fmt::Formatter<'_>, name: &str, place: &Place<K>) -> fmt::Result {
    f.debug_struct(name)
        .field("id", &place.id())
        .field("creator", &place.header().creator)
        .field("state", &place.handle().state())
        .field("site", &format_args!("{}", place.header().site))
        .finish()
}

/// How a handle counts: as an outside handle, or as a capture; a capture a `move` block took over
/// holds the block's lease, and counts as an outside handle once the block has ended (spec §4.2).
// A handle's own state, read and written only by whoever owns the handle.
#[allow(clippy::disallowed_types)]
pub(crate) struct HandleCount {
    internal: std::sync::atomic::AtomicBool,
    lease: std::sync::OnceLock<SharedLease>,
}

impl HandleCount {
    #[allow(clippy::disallowed_types)]
    pub(crate) fn new(internal: bool) -> HandleCount {
        HandleCount { internal: std::sync::atomic::AtomicBool::new(internal), lease: std::sync::OnceLock::new() }
    }
}

/// What a handle holds of its node: a place, or for a node's state or error, the node and an output's index.
pub(crate) trait Held {
    /// The header of the node that schedules it.
    fn header(&self) -> &Header;
    /// That node, type-erased.
    fn erased(&self) -> NodeRef;
}

impl<K: NodeValue> Held for Place<K> {
    fn header(&self) -> &Header {
        Place::header(self)
    }

    fn erased(&self) -> NodeRef {
        Place::erased(self)
    }
}

impl Held for NodeHandle {
    fn header(&self) -> &Header {
        self.0.header()
    }

    fn erased(&self) -> NodeRef {
        self.0.clone()
    }
}

/// Records a new handle: internal in capture mode, otherwise an outside handle.
pub(crate) fn new_ref<P: Held>(node: &P, writes: bool) -> bool {
    if crate::expand::capture::capture(writes, || node.erased()) {
        node.header().lifetime.captured.fetch_add(1, Ordering::SeqCst);
        return true;
    }
    anchor_outside(node, writes)
}

fn anchor_outside<P: Held>(node: &P, writes: bool) -> bool {
    // `writes` is false only for `Accessor` and a state or error reader, which anchor only a node with a body.
    if writes || node.header().kind != Kind::Source {
        crate::engine::lifetime::support::add_anchors(node.header(), 1, || node.erased());
    }
    false
}

/// Records a node a body reaches by a field path, without a handle of its own.
pub(crate) fn record_field<P: Held>(node: &P, writes: bool) {
    let _ = crate::expand::capture::capture(writes, || node.erased());
}

/// Flags a handle a `move` body takes as internal, under the expansion's lease; its anchoring
/// count drops after creation.
pub(crate) fn take_moved<P: Held>(node: &P, count: &HandleCount, writes: bool, anchoring: bool) {
    if !crate::expand::capture::capture(writes, || node.erased()) {
        return;
    }
    if count.internal.swap(true, Ordering::Relaxed) {
        return;
    }
    let erased: NodeRef = node.erased();
    node.header().lifetime.captured.fetch_add(1, Ordering::SeqCst);
    let lease: SharedLease = crate::expand::capture::lease();
    lease.take(erased.clone(), anchoring);
    let _ = count.lease.set(lease);
    if anchoring {
        crate::expand::capture::moved(erased);
    }
}

/// Releases a handle; dropping the last anchoring handle may settle its node (spec §10.1), and the
/// last captured one may leave a memo unread (spec §12).
pub(crate) fn drop_ref<P: Held>(node: &P, count: &HandleCount, anchoring: bool) {
    let header: &Header = node.header();
    if count.internal.load(Ordering::Relaxed) {
        let ended: bool = count.lease.get().is_some_and(|lease: &SharedLease| !lease.release(header.id));
        if !ended {
            let before: usize = header.lifetime.captured.fetch_sub(1, Ordering::SeqCst);
            debug_assert!(before > 0, "lithia: a captured handle dropped a count it did not hold");
            if before == 1 {
                crate::engine::lifetime::support::check_unread(header);
            }
            return;
        }
    }
    let last: bool = anchoring && {
        let before: usize = header.lifetime.anchors.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(
            before & !crate::engine::lifetime::support::RISING > 0,
            "lithia: a handle dropped an anchor it did not hold"
        );
        before & !crate::engine::lifetime::support::RISING == 1
    };
    if last {
        crate::engine::lifetime::support::raise_fallen(node.erased());
    }
}

macro_rules! kind_of {
    ($ty:ident, $writes:expr) => {
        impl<K: NodeValue> $ty<K> {
            fn writes() -> bool {
                $writes
            }

            fn anchoring(node: &Place<K>) -> bool {
                $writes || node.header().kind != Kind::Source
            }
        }
    };
}

kind_of!(SourceNode, true);
kind_of!(DerivedNode, true);
kind_of!(Accessor, false);

macro_rules! handle_id {
    ($ty:ident) => {
        impl<K: NodeValue> $ty<K> {
            /// The node's identity, the same through every handle and view of it; an output has its own (spec §5.1).
            /// `assert_eq!(count.accessor().id(), count.id());`
            pub fn id(&self) -> NodeId {
                self.place().id()
            }
        }

        /// A probe compares by `id()`, so two outputs of one host-node are two inputs (spec §4.7).
        impl<K: NodeValue> crate::expand::keyed::HandleId for $ty<K> {
            fn __lithia_node_id(&self) -> NodeId {
                self.place().id()
            }
        }
    };
}

handle_id!(SourceNode);
handle_id!(DerivedNode);
handle_id!(Accessor);
handle_id!(Setter);

readable!(SourceNode);
readable!(DerivedNode);
readable!(Accessor);

impl<K: NodeValue> sealed::Sealed for Setter<K> {}

impl<K: NodeValue> Clone for Setter<K> {
    fn clone(&self) -> Self {
        Setter { internal: HandleCount::new(new_ref(self.place(), true)), place: self.place().clone() }
    }
}

impl<K: NodeValue> Drop for Setter<K> {
    fn drop(&mut self) {
        drop_ref(self.place(), self.count(), true);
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
            .field("site", &format_args!("{}", self.place().header().site))
            .finish()
    }
}

macro_rules! writable {
    ($ty:ident) => {
        impl<K: NodeValue> Writable for $ty<K> {
            type Value = K;
            #[track_caller]
            fn set(&self, value: K) {
                if self.place().write(false, move |_: &K| value).is_err() {
                    self.place().ghost_write_panic();
                }
            }
            #[track_caller]
            fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
                // A write fails before it computes the new value, so a rejected value is still here.
                let mut held: Option<K> = Some(value);
                let written: Result<(), Ghosted> =
                    self.place().write(false, |_: &K| -> K { held.take().expect("a write computes its value once") });
                written.map_err(|_: Ghosted| Rejected(held.take().expect("a rejected write keeps its value")))
            }
        }

        impl<K: NodeValue> $ty<K> {
            /// Replaces the value; every read sees it immediately. Panics on a ghost.
            #[track_caller]
            pub fn set(&self, value: K) {
                Writable::set(self, value)
            }

            /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
            #[track_caller]
            pub fn try_set(&self, value: K) -> Result<(), Rejected<K>> {
                Writable::try_set(self, value)
            }
        }
    };
}

writable!(SourceNode);
writable!(Setter);

impl<K: NodeValue> SourceNode<K> {
    /// Replaces the value with `f(&old)` under the node's write lock. Panics on a ghost.
    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&K) -> K) {
        if self.try_update(f).is_err() {
            self.place().ghost_write_panic();
        }
    }

    /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), Ghosted> {
        self.place().write(true, f)
    }

    /// Mutates a copy of the value in place and publishes it; requires `K: Clone` only here.
    /// `history.modify(|v: &mut Vec<u32>| v.push(1));`
    #[track_caller]
    pub fn modify(&self, f: impl FnOnce(&mut K))
    where
        K: Clone,
    {
        if self.try_modify(f).is_err() {
            self.place().ghost_write_panic();
        }
    }

    /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
    #[track_caller]
    pub fn try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), Ghosted>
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
        crate::engine::lifetime::support::add_anchors(self.place().header(), 1, || self.place().erased());
        Setter { place: self.place().clone(), internal: HandleCount::new(false) }
    }

    /// Lets this node live by its handles alone; nodes hanging off it stop with it (spec §10.2).
    /// Marks the node for every holder, for good. `let input: SourceNode<Req> = node!(req).scoped();`
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        let erased: NodeRef = self.place().erased();
        crate::engine::lifetime::support::scope(&erased);
        self
    }
}

impl<K: NodeValue> DerivedNode<K> {
    /// Read-only view of this node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K> {
        Accessor::outside(self.place())
    }

    /// Lets this node live by its handles alone; nodes hanging off it stop with it (spec §10.2).
    /// Marks the node for every holder, for good. `let price: DerivedNode<f64> = node!(|input| calc(&input.get())).scoped();`
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self {
        let erased: NodeRef = self.place().erased();
        crate::engine::lifetime::support::scope(&erased);
        self
    }
}

// A view from the handle that grants it, by value or by reference, as its `accessor()` or `setter()` makes
// it (spec §3.3). Written out, so a compile error lists them as they are.
impl<K: NodeValue> From<SourceNode<K>> for Accessor<K> {
    fn from(node: SourceNode<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<&SourceNode<K>> for Accessor<K> {
    fn from(node: &SourceNode<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<DerivedNode<K>> for Accessor<K> {
    fn from(node: DerivedNode<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<&DerivedNode<K>> for Accessor<K> {
    fn from(node: &DerivedNode<K>) -> Accessor<K> {
        node.accessor()
    }
}

impl<K: NodeValue> From<SourceNode<K>> for Setter<K> {
    fn from(node: SourceNode<K>) -> Setter<K> {
        node.setter()
    }
}

impl<K: NodeValue> From<&SourceNode<K>> for Setter<K> {
    fn from(node: &SourceNode<K>) -> Setter<K> {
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

capability!(Reflow, __lithia_reflow_node, SourceNode, DerivedNode, Setter);
capability!(Dispose, __lithia_dispose_node, SourceNode, DerivedNode);

impl NodeHandle {
    /// The node's state as last told; an output's is its host-node's, and `Pending` until it is first emitted (spec
    /// §3.4, §3.7 rule 5).
    pub(crate) fn state(&self) -> State {
        let state: State = self.0.header().state();
        match (self.1, state) {
            (Some(index), State::Ready)
                if self
                    .0
                    .header()
                    .outputs()
                    .get(index as usize)
                    .is_some_and(|output: &Arc<dyn crate::engine::graph::outputs::AnyOutput>| !output.is_emitted()) =>
            {
                State::Pending
            }
            _ => state,
        }
    }

    /// The node's error as last told, an output's its host-node's (spec §3.4, §3.7 rule 5).
    pub(crate) fn error(&self) -> Option<Arc<crate::Failure>> {
        self.0.header().told_error()
    }
}
