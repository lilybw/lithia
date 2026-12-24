// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs' cells: sub-nodes a host-node's body feeds through `emit`, each with its change stamp (spec §3.7, §7.6).

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::Ref;
use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::options::Equals;
use crate::api::value::NodeValue;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::ChangeSender;
use crate::engine::sync::{AtomicBool, Mutex};
use crate::engine::word::ValueCell;

/// An emitted value, before it lands in its output.
pub(crate) type AnyValue = Arc<dyn Any + Send + Sync>;

/// Values an item's outputs displaced, by output index, dropped once the write lock is released.
pub(crate) type DisplacedOutputs = Vec<(u32, AnyValue)>;

/// Drops what `outputs` displaced, off the protocol where a drop may run user code (spec §10.3).
pub(crate) fn release(outputs: &[Arc<dyn AnyOutput>], displaced: DisplacedOutputs, runtime: Option<&Handle>) {
    for (index, value) in displaced {
        if let Some(cell) = outputs.get(index as usize) {
            cell.drop_displaced(value, runtime);
        }
    }
}

/// The sub-node of the output at `index`: sub-node 0 is the host-node's own value (spec §7.6).
pub(crate) fn sub_node_of(index: u32) -> SubNodeSet {
    let sub_node: u8 = u8::try_from(index + 1).unwrap_or(SubNode::VALUES - 1).min(SubNode::VALUES - 1);
    SubNodeSet::from(SubNode::value(sub_node))
}

/// The sub-node bit of a host-node's own value.
pub(crate) fn own_value() -> SubNodeSet {
    SubNodeSet::from(SubNode::value(0))
}

/// The change stamps a host-node with `outputs` outputs has: its own value's and one per output,
/// outputs past the last stamp sharing it (spec §3.7 rule 6).
pub(crate) fn value_count(outputs: usize) -> u8 {
    u8::try_from(outputs + 1).unwrap_or(SubNode::VALUES).min(SubNode::VALUES)
}

/// One output's cell: its value in an `Arc` of its own, its comparator, its streams and whether it
/// has been emitted yet (spec §3.7 rules 1, 3, 5).
pub(crate) struct OutputCell<T: NodeValue> {
    pub(crate) value: ValueCell<T>,
    equals: Option<Equals<T>>,
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    emitted: AtomicBool,
    /// For an output every run emits: its first emit lands whatever it holds, which is no value of its own.
    first: AtomicBool,
    pub(crate) index: u32,
    /// The output's own identity, as its handles' `id()` gives it: a node to whoever uses it (spec §3.7 rule 1).
    pub(crate) id: NodeId,
}

impl<T: NodeValue> OutputCell<T> {
    /// The cell of the output at `index`: its first value `init`, emitted already where every run emits it, and
    /// compared with `equals` (spec §3.7 rules 3, 5).
    pub(crate) fn new(index: u32, init: Option<T>, never_pending: bool, equals: Option<Equals<T>>) -> OutputCell<T> {
        OutputCell {
            value: ValueCell::new(init),
            equals,
            changes: Mutex::new(None),
            emitted: AtomicBool::new(never_pending),
            first: AtomicBool::new(never_pending),
            index,
            id: crate::engine::graph::ids::next_node_id(),
        }
    }

    /// Whether `next` differs from the current value; a cell with no value yet always differs.
    fn differs(&self, current: Option<&Ref<T>>, next: &T) -> bool {
        match (current, &self.equals) {
            (Some(current), Some(equals)) => {
                let _guard: crate::engine::context::ClosureGuard = crate::engine::context::ClosureGuard::enter();
                !equals.changed(current, next).is_empty()
            }
            _ => true,
        }
    }

    /// Lands `next` under the host-node's write lock unless its comparator finds it equal, stamped before any reader
    /// sees it (spec §11.4 step 5); the stamp, if any, and the displaced value or `next`, to drop off the protocol.
    pub(crate) fn land(&self, next: T, stamp: impl FnOnce() -> Stamp) -> (Option<Stamp>, Option<Arc<T>>) {
        let current: Option<Ref<T>> = self.value.load();
        let first: bool = self.first.swap(false, Ordering::AcqRel);
        if !first && !self.differs(current.as_ref(), &next) {
            // A word's value needs no dropping off the protocol.
            return (None, (!crate::engine::word::is_word::<T>()).then(|| Arc::new(next)));
        }
        drop(current);
        // Before the stamp, which moves its host-node's state stamp on a first emit, as a value lands before its own.
        self.emitted.store(true, Ordering::Release);
        let (previous, taken): (Option<Arc<T>>, Stamp) = self.value.replace_then(Some(next), stamp);
        (Some(taken), previous)
    }

    /// `land` for a value already in its `Arc`, as an emit boxes it: it lands in that box.
    fn land_shared(&self, next: Arc<T>, stamp: impl FnOnce() -> Stamp) -> (Option<Stamp>, Option<Arc<T>>) {
        let current: Option<Ref<T>> = self.value.load();
        let first: bool = self.first.swap(false, Ordering::AcqRel);
        if !first && !self.differs(current.as_ref(), &next) {
            return (None, Some(next));
        }
        drop(current);
        self.emitted.store(true, Ordering::Release);
        let (previous, taken): (Option<Arc<T>>, Stamp) = self.value.replace_shared_then(next, stamp);
        (Some(taken), previous)
    }

    /// Whether an emit of `next` would change nothing: its comparator finds it equal to the value,
    /// and the output's first emit, which lands whatever it holds, has landed (spec §3.7 rules 3, 5).
    pub(crate) fn unchanged_by(&self, next: &T) -> bool {
        let Some(equals) = &self.equals else {
            return false;
        };
        if self.first.load(Ordering::Acquire) {
            return false;
        }
        // Compared on a clone, as the land compares, so no user code runs under the cell's lock (spec §11.4 step 1).
        let Some(current) = self.value.load() else {
            return false;
        };
        let _guard: crate::engine::context::ClosureGuard = crate::engine::context::ClosureGuard::enter();
        equals.changed(&current, next).is_empty()
    }

    /// Wakes the output's change streams.
    pub(crate) fn notify(&self) {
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
    /// The cell as `Any`, borrowed, to reach its value type.
    fn as_any(&self) -> &(dyn Any + Send + Sync);
    /// Lands an emitted value, stamped with `stamp` before any reader can see it; the stamp, or none if
    /// it changed nothing. The value it displaced, or the emitted one when equal, goes to `displaced`.
    fn land_any(&self, value: AnyValue, displaced: &mut DisplacedOutputs, stamp: &dyn Fn() -> Stamp) -> Option<Stamp>;
    /// Drops a value `land_any` displaced, off the protocol where its drop may run user code.
    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>);
    /// Lands the value a creation run emitted, or the output's init when it emitted none.
    fn settle_first(&self);
    /// Wakes the output's change streams.
    fn notify(&self);
    /// Whether the output has been emitted.
    fn is_emitted(&self) -> bool;
    /// The output's own identity (spec §5.1).
    fn id(&self) -> crate::engine::graph::ids::NodeId;
    /// Ends the output's streams and drops its value off the protocol, as its host-node's disposal does.
    fn release(&self, drop_value: bool, runtime: Option<&Handle>);
}

impl<T: NodeValue> AnyOutput for OutputCell<T> {
    fn into_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn as_any(&self) -> &(dyn Any + Send + Sync) {
        self
    }

    fn land_any(&self, value: AnyValue, displaced: &mut DisplacedOutputs, stamp: &dyn Fn() -> Stamp) -> Option<Stamp> {
        // The emit's box is the output's from now on: it is not unwrapped and boxed again.
        let value: Arc<T> = match value.downcast::<T>() {
            Ok(value) => value,
            Err(_) => panic!("lithia: an emit of output {} has the wrong type", self.index),
        };
        let (taken, left): (Option<Stamp>, Option<Arc<T>>) = self.land_shared(value, stamp);
        if let Some(left) = left {
            displaced.push((self.index, left));
        }
        taken
    }

    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>) {
        if let Ok(value) = value.downcast::<T>() {
            crate::engine::lifetime::drops::drop_value(value, runtime);
        }
    }

    fn settle_first(&self) {
        if self.value.load().is_none() {
            panic!("lithia: output {} was neither emitted by its body nor given an init", self.index);
        }
    }

    fn notify(&self) {
        OutputCell::notify(self);
    }

    fn is_emitted(&self) -> bool {
        self.emitted()
    }

    fn id(&self) -> crate::engine::graph::ids::NodeId {
        self.id
    }

    fn release(&self, drop_value: bool, runtime: Option<&Handle>) {
        self.changes.lock().take();
        if drop_value && let Some(value) = self.value.replace(None) {
            crate::engine::lifetime::drops::drop_value(value, runtime);
        }
    }
}

/// A host-node's outputs, in the order it declares them.
pub(crate) type OutputCells = Box<[Arc<dyn AnyOutput>]>;

/// The typed cell of the output at `index` among `outputs`.
pub(crate) fn typed_cell<T: NodeValue>(outputs: &[Arc<dyn AnyOutput>], index: u32) -> Arc<OutputCell<T>> {
    let cell: Arc<dyn AnyOutput> =
        outputs.get(index as usize).unwrap_or_else(|| panic!("lithia: no output {index} on this host-node")).clone();
    match cell.into_any().downcast::<OutputCell<T>>() {
        Ok(cell) => cell,
        Err(_) => panic!("lithia: output {index} has another value type"),
    }
}

/// One emit of a poll: the output's index and its new value.
pub(crate) struct Emit {
    pub(crate) index: u32,
    pub(crate) value: AnyValue,
}

/// The emits of one poll of a host-node's body; empty for a body that emitted nothing.
pub(crate) type Emits = Vec<Emit>;
