// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: sub-nodes a host-node's body feeds through `emit`, kept as ports of the host-node (spec §3.7, §7.6).

use std::any::Any;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::access::ports::{Port, PortSet};
use crate::graph::node::ChangeSender;
use crate::options::Equals;
use crate::sync::{ArcCell, AtomicBool, Mutex};
use crate::value::NodeValue;

/// An emitted value, before it lands in its output.
pub(crate) type AnyValue = Arc<dyn Any + Send + Sync>;

/// Values an item's outputs displaced, by output index, dropped once the write lock is released.
pub(crate) type Displaced = Vec<(u32, AnyValue)>;

/// Drops what `outputs` displaced, off the protocol where a drop may run user code (spec §10.3).
pub(crate) fn release(outputs: &Outputs, displaced: Displaced, runtime: Option<&Handle>) {
    for (index, value) in displaced {
        if let Some(cell) = outputs.get(index as usize) {
            cell.drop_displaced(value, runtime);
        }
    }
}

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

/// The port of the output at `index`: port 0 is the host-node's own value (spec §7.6).
pub(crate) fn port_of(index: u32) -> PortSet {
    let port: u8 = u8::try_from(index + 1).unwrap_or(Port::VALUES - 1).min(Port::VALUES - 1);
    PortSet::from(Port::value(port))
}

/// The port of a host-node's own value.
pub(crate) fn own_port() -> PortSet {
    PortSet::from(Port::value(0))
}

/// The value ports a host-node with `outputs` outputs has: its own value's and one per output,
/// outputs past the last port sharing it (spec §3.7 rule 6).
pub(crate) fn port_count(outputs: usize) -> u8 {
    u8::try_from(outputs + 1).unwrap_or(Port::VALUES).min(Port::VALUES)
}

/// One output's cell: its value in an `Arc` of its own, its comparator, its streams and whether it
/// has been emitted yet (spec §3.7 rules 1, 3, 5).
pub(crate) struct OutputCell<T: NodeValue> {
    pub(crate) value: ArcCell<T>,
    equals: Option<Equals<T>>,
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    /// Set once a change stream exists, so a change of an output without one takes no lock.
    pub(crate) streamed: AtomicBool,
    emitted: AtomicBool,
    /// For an output every run emits: its first emit lands whatever it holds, which is no value of its own.
    first: AtomicBool,
    pub(crate) index: u32,
}

impl<T: NodeValue> OutputCell<T> {
    /// Whether `next` differs from the current value; a cell with no value yet always differs.
    fn differs(&self, current: Option<&Arc<T>>, next: &T) -> bool {
        match (current, &self.equals) {
            (Some(current), Some(equals)) => {
                let _guard: crate::context::ClosureGuard = crate::context::ClosureGuard::enter();
                !equals.changed(current, next).is_empty()
            }
            _ => true,
        }
    }

    /// Lands `next` unless its comparator finds it equal; the value it displaced, or `next` when
    /// equal, is returned to drop off the protocol. Called under the host-node's write lock.
    pub(crate) fn land(&self, next: T) -> (bool, Option<Arc<T>>) {
        let current: Option<Arc<T>> = self.value.load_full();
        let first: bool = self.first.swap(false, Ordering::AcqRel);
        if !first && !self.differs(current.as_ref(), &next) {
            return (false, Some(Arc::new(next)));
        }
        drop(current);
        let previous: Option<Arc<T>> = self.value.swap(Some(Arc::new(next)));
        self.emitted.store(true, Ordering::Release);
        (true, previous)
    }

    /// Wakes the output's change streams, if it has any (spec §3.7 rule 1).
    pub(crate) fn notify(&self) {
        // As for a node's streams (`Header::notify_changes`): a stream sets this before its first
        // read of the value, which the value cell's lock orders against this change, so either that
        // read sees the change or this load sees the stream.
        if !self.streamed.load(Ordering::Acquire) {
            return;
        }
        if let Some(sender) = self.changes.lock().as_ref() {
            sender.send_modify(|seq: &mut u64| *seq += 1);
        }
    }

    /// Whether the output has been emitted since its host-node was made (spec §3.7 rule 5).
    pub(crate) fn emitted(&self) -> bool {
        self.emitted.load(Ordering::Acquire)
    }
}

/// An output's cell of any value type, as its host-node holds it.
pub(crate) trait AnyOutput: Send + Sync + 'static {
    /// The cell as `Any`, to recover its value type.
    fn into_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
    /// Lands an emitted value; whether it changed the output. The value it displaced, or the
    /// emitted one when equal, goes to `displaced`, to drop once the write lock is released.
    fn land_any(&self, value: AnyValue, displaced: &mut Displaced) -> bool;
    /// Drops a value `land_any` displaced, off the protocol where its drop may run user code.
    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>);
    /// Lands the value a creation run emitted, or the output's init when it emitted none.
    fn settle_first(&self);
    /// Wakes the output's change streams.
    fn notify(&self);
    /// Whether the output has been emitted.
    fn is_emitted(&self) -> bool;
    /// Ends the output's streams and drops its value off the protocol, as its host-node's disposal does.
    fn release(&self, drop_value: bool, runtime: Option<&Handle>);
}

impl<T: NodeValue> AnyOutput for OutputCell<T> {
    fn into_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn land_any(&self, value: AnyValue, displaced: &mut Displaced) -> bool {
        let value: Arc<T> = match value.downcast::<T>() {
            Ok(value) => value,
            Err(_) => panic!("lithia: an emit of output {} has the wrong type", self.index),
        };
        let next: T = match Arc::try_unwrap(value) {
            Ok(next) => next,
            Err(_) => unreachable!("lithia: an emitted value is held once"),
        };
        let (changed, left): (bool, Option<Arc<T>>) = self.land(next);
        if let Some(left) = left {
            displaced.push((self.index, left));
        }
        changed
    }

    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>) {
        if let Ok(value) = value.downcast::<T>() {
            crate::lifetime::drops::drop_value(value, runtime);
        }
    }

    fn settle_first(&self) {
        if self.value.load_full().is_none() {
            panic!("lithia: output {} was neither emitted by its body nor given an init", self.index);
        }
    }

    fn notify(&self) {
        OutputCell::notify(self);
    }

    fn is_emitted(&self) -> bool {
        self.emitted()
    }

    fn release(&self, drop_value: bool, runtime: Option<&Handle>) {
        self.changes.lock().take();
        if drop_value && let Some(value) = self.value.swap(None) {
            crate::lifetime::drops::drop_value(value, runtime);
        }
    }
}

/// An output as `node!` declares it, before its host-node is made.
#[doc(hidden)]
pub struct OutputDecl(pub(crate) Arc<dyn AnyOutput>, pub(crate) u32);

/// Declares the output `out`: its first value `init`, none where its body's creation run emits
/// it; `never_pending` where every run emits it; its comparator from `options` (spec §3.7).
#[doc(hidden)]
pub fn output_decl<T, I>(
    out: Out<T>,
    init: Option<T>,
    never_pending: bool,
    options: crate::options::Options<T>,
    implicit: I,
) -> OutputDecl
where
    T: NodeValue,
    I: FnOnce(crate::options::Implicit<T>) -> Option<Equals<T>>,
{
    let options: crate::options::Options<T> = options.or_implicit(implicit);
    let cell: OutputCell<T> = OutputCell {
        value: ArcCell::new(init.map(Arc::new)),
        equals: options.equals,
        changes: Mutex::new(None),
        streamed: AtomicBool::new(false),
        emitted: AtomicBool::new(never_pending),
        first: AtomicBool::new(never_pending),
        index: out.index(),
    };
    OutputDecl(Arc::new(cell), out.index())
}

/// A host-node's outputs, in the order it declares them.
pub(crate) type Outputs = Box<[Arc<dyn AnyOutput>]>;

/// Orders declared outputs by index; each index is declared once, from zero up.
pub(crate) fn outputs_of(decls: Vec<OutputDecl>) -> Outputs {
    let mut decls: Vec<OutputDecl> = decls;
    decls.sort_by_key(|decl: &OutputDecl| decl.1);
    debug_assert!(
        decls.iter().enumerate().all(|(i, decl): (usize, &OutputDecl)| decl.1 as usize == i),
        "lithia: outputs are declared once each, from zero up"
    );
    decls.into_iter().map(|decl: OutputDecl| decl.0).collect()
}

/// The typed cell of output `out` among `outputs`.
pub(crate) fn typed_cell<T: NodeValue>(outputs: &Outputs, out: Out<T>) -> Arc<OutputCell<T>> {
    let cell: Arc<dyn AnyOutput> = outputs
        .get(out.index() as usize)
        .unwrap_or_else(|| panic!("lithia: no output {} on this host-node", out.index()))
        .clone();
    match cell.into_any().downcast::<OutputCell<T>>() {
        Ok(cell) => cell,
        Err(_) => panic!("lithia: output {} has another value type", out.index()),
    }
}

/// One emit of a poll: the output's index and its new value.
pub(crate) struct Emit {
    pub(crate) index: u32,
    pub(crate) value: AnyValue,
}

/// The emits of one poll of a host-node's body; empty for a body that emitted nothing.
pub(crate) type Emits = Vec<Emit>;

crate::sync::thread_local! {
    /// The emits of the host-node bodies being polled on this thread, innermost last.
    static SINKS: RefCell<Vec<Emits>> = const { RefCell::new(Vec::new()) };
}

/// Collects the emits of a host-node's body while it is polled or called; a body run inside
/// another's, as a source host-node's creation run is, collects its own.
#[must_use = "emits are collected only while the sink lives"]
pub(crate) struct Sink(PhantomData<*const ()>);

impl Sink {
    /// Starts collecting.
    pub(crate) fn enter() -> Sink {
        SINKS.with(|sinks: &RefCell<Vec<Emits>>| sinks.borrow_mut().push(Vec::new()));
        Sink(PhantomData)
    }

    /// The emits collected so far.
    pub(crate) fn take(&self) -> Emits {
        SINKS.with(|sinks: &RefCell<Vec<Emits>>| sinks.borrow_mut().last_mut().map(std::mem::take).unwrap_or_default())
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        let left: Option<Emits> = SINKS.with(|sinks: &RefCell<Vec<Emits>>| sinks.borrow_mut().pop());
        drop(left);
    }
}

/// Emits `value` to output `out` of the host-node whose body is running (spec §3.7 rule 2).
/// `emit(Out::<u32>::new(0), 3);`
#[doc(hidden)]
#[track_caller]
pub fn emit<T: NodeValue>(out: Out<T>, value: T) {
    let mut held: Option<AnyValue> = Some(Arc::new(value));
    SINKS.with(|sinks: &RefCell<Vec<Emits>>| {
        if let (Some(emits), Some(value)) = (sinks.borrow_mut().last_mut(), held.take()) {
            emits.push(Emit { index: out.index(), value });
        }
    });
    assert!(held.is_none(), "lithia: `emit` works only in the body of a node! that declares outputs");
}
