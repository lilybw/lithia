// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs' cells: sub-nodes a host-node's body feeds through `emit`, each with its change stamp (spec §3.7, §7.6).

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::Ref;
use crate::api::options::Equals;
use crate::api::value::NodeValue;
use crate::engine::graph::awaited::{LatestWrite, WriteCount};
use crate::engine::graph::ids::{AtomicBitsCell, NodeId, Stamp};
use crate::engine::graph::node::ChangeSender;
use crate::engine::sync::{AtomicBool, Mutex};
use crate::engine::value_cell::ValueCell;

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

/// An output's comparator: one that owns data stands behind a lock, for freeing to take it from a cell a handle holds.
enum OutputComparator<T: NodeValue> {
    /// None, or one whose drop runs no user code.
    DroppedWithCell(Option<Equals<T>>),
    /// One that owns data, until its host-node is freed (spec §10.3).
    ReleasedWhenFreed(Box<Mutex<Option<Equals<T>>>>),
}

impl<T: NodeValue> OutputComparator<T> {
    fn new(equals: Option<Equals<T>>) -> OutputComparator<T> {
        match equals {
            Some(equals) if equals.owns_data() => {
                OutputComparator::ReleasedWhenFreed(Box::new(Mutex::new(Some(equals))))
            }
            equals => OutputComparator::DroppedWithCell(equals),
        }
    }
}

/// One output's cell: its value in an `Arc` of its own, its comparator, its streams and whether it
/// has been emitted yet (spec §3.7 rules 1, 3, 5).
pub(crate) struct OutputCell<T: NodeValue> {
    pub(crate) value: ValueCell<T>,
    equals: OutputComparator<T>,
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    emitted: AtomicBool,
    /// For an output every run emits: its first emit lands whatever it holds, which is no value of its own.
    first: AtomicBool,
    pub(crate) index: u32,
    /// The output's own identity, as its handles' `id()` gives it: a node to whoever uses it (spec §3.7 rule 1).
    pub(crate) id: NodeId,
    /// The stamp of its last change, a sub-node's of its host-node (spec §7.6).
    pub(crate) stamp: AtomicBitsCell<Stamp>,
    /// Its latest write, and what that still awaits (spec §3.6).
    pub(crate) latest: LatestWrite,
}

impl<T: NodeValue> OutputCell<T> {
    /// The cell of the output at `index`: its first value `init`, emitted already where every run emits it, and
    /// compared with `equals` (spec §3.7 rules 3, 5).
    pub(crate) fn new(index: u32, init: Option<T>, never_pending: bool, equals: Option<Equals<T>>) -> OutputCell<T> {
        OutputCell {
            value: ValueCell::new(init),
            equals: OutputComparator::new(equals),
            changes: Mutex::new(None),
            emitted: AtomicBool::new(never_pending),
            first: AtomicBool::new(never_pending),
            index,
            id: crate::engine::graph::ids::next_node_id(),
            stamp: AtomicBitsCell::new(Stamp::NONE),
            latest: LatestWrite::default(),
        }
    }

    /// Whether `next` differs from the current value; a cell with no value yet always differs.
    fn differs(&self, current: Option<&Ref<T>>, next: &T) -> bool {
        let Some(current) = current else { return true };
        // A copy, so the comparator runs unlocked; the slot keeps its own, as no comparison overlaps freeing.
        let copy: Option<Equals<T>>;
        let equals: Option<&Equals<T>> = match &self.equals {
            OutputComparator::DroppedWithCell(equals) => equals.as_ref(),
            OutputComparator::ReleasedWhenFreed(slot) => {
                copy = slot.lock().clone();
                copy.as_ref()
            }
        };
        let Some(equals) = equals else { return true };
        let _guard: crate::engine::context::ClosureGuard = crate::engine::context::ClosureGuard::enter();
        equals.differs(current, next).is_some()
    }

    /// Takes `next` and lands it under the host-node's write lock unless its comparator finds it equal (spec §11.4 step
    /// 5); the stamp, if any, and the value displaced or refused, to drop off the protocol.
    pub(crate) fn land(&self, next: &mut Option<T>, stamp: impl FnOnce() -> Stamp) -> (Option<Stamp>, Option<Arc<T>>) {
        let current: Option<Ref<T>> = self.value.load();
        let first: bool = self.first.swap(false, Ordering::AcqRel);
        // Compared where it is: a comparator that panics leaves it with the caller (spec §10.3).
        if !first && next.as_ref().is_some_and(|value: &T| !self.differs(current.as_ref(), value)) {
            // A word's value needs no dropping off the protocol.
            let refused: Option<T> = next.take().filter(|_: &T| !crate::engine::value_cell::is_word::<T>());
            return (None, refused.map(Arc::new));
        }
        drop(current);
        // Before the stamp, which moves its host-node's state stamp on a first emit, as a value lands before its own.
        self.emitted.store(true, Ordering::Release);
        let (previous, taken): (Option<Arc<T>>, Stamp) = self.value.replace_then(next.take(), stamp);
        (Some(taken), previous)
    }

    /// Lands `next`, found to differ already, in the box an emit made it in; its stamp and the value it displaced.
    fn land_shared(&self, next: Arc<T>, stamp: impl FnOnce() -> Stamp) -> (Option<Arc<T>>, Stamp) {
        self.first.store(false, Ordering::Release);
        self.emitted.store(true, Ordering::Release);
        self.value.replace_shared_then(next, stamp)
    }

    /// Its value, taken out: a source host-node's own, once its creation run has ended (spec §3.7 rule 4).
    pub(crate) fn take_value(&self) -> Option<T> {
        self.value.take()
    }

    /// Wakes the output's change streams.
    pub(crate) fn notify(&self) {
        crate::engine::graph::node::wake_streams(&self.changes);
    }

    /// Whether a change now ends the output's own `Pending` or failure: its first, or that of a value it awaits.
    pub(crate) fn shows_with_next(&self) -> bool {
        !self.emitted() || self.latest.is_awaiting() || self.latest.failure().is_some()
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
    /// Whether landing the emitted `value` would change the output, by its comparator (spec §6.4).
    fn differs_any(&self, value: &AnyValue) -> bool;
    /// Lands an emitted value `differs_any` found to change the output, stamped with `stamp` before any reader can see
    /// it; the stamp. The value it displaced goes to `displaced`.
    fn land_any(&self, value: AnyValue, displaced: &mut DisplacedOutputs, stamp: &dyn Fn() -> Stamp) -> Stamp;
    /// Drops a value `land_any` displaced, off the protocol where its drop may run user code.
    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>);
    /// Lands the value a creation run emitted, or the output's init when it emitted none.
    fn settle_first(&self);
    /// Wakes the output's change streams.
    fn notify(&self);
    /// Whether the output has been emitted.
    fn is_emitted(&self) -> bool;
    /// `OutputCell::shows_with_next`.
    fn shows_with_next(&self) -> bool;
    /// Its latest write.
    fn latest(&self) -> &LatestWrite;
    /// Lets the next value land whatever its comparator says, where none was emitted yet: a value awaited shows as it
    /// arrives, equal to the first value or not.
    fn lands_next_if_first(&self);
    /// The output's own identity (spec §5.1).
    fn id(&self) -> crate::engine::graph::ids::NodeId;
    /// The stamp of its last change (spec §7.6).
    fn stamp(&self) -> &AtomicBitsCell<Stamp>;
    /// Ends the output's streams and, if `drop_value`, drops its value off the protocol: at disposal or freeing.
    fn release(&self, drop_value: bool, runtime: Option<&Handle>);
    /// Drops a comparator that owns data off the protocol, as its host-node is freed (spec §10.3).
    fn release_comparator(&self, runtime: Option<&Handle>);
}

impl<T: NodeValue> AnyOutput for OutputCell<T> {
    fn into_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn differs_any(&self, value: &AnyValue) -> bool {
        let Some(value) = value.downcast_ref::<T>() else {
            panic!("lithia: an emit of output {} has the wrong type", self.index);
        };
        self.first.load(Ordering::Acquire) || self.differs(self.value.load().as_ref(), value)
    }

    fn land_any(&self, value: AnyValue, displaced: &mut DisplacedOutputs, stamp: &dyn Fn() -> Stamp) -> Stamp {
        // The emit's box is the output's from now on: it is not unwrapped and boxed again.
        let value: Arc<T> = match value.downcast::<T>() {
            Ok(value) => value,
            Err(_) => panic!("lithia: an emit of output {} has the wrong type", self.index),
        };
        let (previous, taken): (Option<Arc<T>>, Stamp) = self.land_shared(value, stamp);
        if let Some(previous) = previous {
            displaced.push((self.index, previous));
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

    fn shows_with_next(&self) -> bool {
        OutputCell::shows_with_next(self)
    }

    fn latest(&self) -> &LatestWrite {
        &self.latest
    }

    fn lands_next_if_first(&self) {
        if !self.emitted() {
            self.first.store(true, Ordering::Release);
        }
    }

    fn id(&self) -> crate::engine::graph::ids::NodeId {
        self.id
    }

    fn stamp(&self) -> &AtomicBitsCell<Stamp> {
        &self.stamp
    }

    fn release(&self, drop_value: bool, runtime: Option<&Handle>) {
        // Dropped with the lock released, as ending the streams wakes their tasks (spec §11.4 step 1).
        let sender: Option<ChangeSender> = self.changes.lock().take();
        drop(sender);
        if drop_value && let Some(value) = self.value.replace(None) {
            crate::engine::lifetime::drops::drop_value(value, runtime);
        }
    }

    fn release_comparator(&self, runtime: Option<&Handle>) {
        if let OutputComparator::ReleasedWhenFreed(slot) = &self.equals {
            let taken: Option<Equals<T>> = slot.lock().take();
            if let Some(equals) = taken {
                equals.release(runtime);
            }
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
    /// The write it is the value of, where it was awaited; it lands only while that is the output's latest.
    pub(crate) awaited: Option<WriteCount>,
}

/// What one `emit { … }` names, each output once.
pub(crate) type Emits = Vec<Emit>;

/// Which of the emits of one `emit { … }` change their outputs, in the emits' order.
pub(crate) type EmitsThatDiffer = smallvec::SmallVec<[bool; 4]>;

/// Compares each of `emits` with its output's value, by the output's comparator: all are compared before any lands,
/// so a comparator that panics leaves every output as it was (spec §3.7 rule 2).
pub(crate) fn compare_together(outputs: &[Arc<dyn AnyOutput>], emits: &Emits) -> EmitsThatDiffer {
    emits.iter().map(|emit: &Emit| outputs[emit.index as usize].differs_any(&emit.value)).collect()
}

/// Hands each of `emits` that `differs` says changes its output to `land`, and the others' values to `displaced`.
pub(crate) fn land_together(
    outputs: &[Arc<dyn AnyOutput>],
    emits: &mut Emits,
    differs: EmitsThatDiffer,
    displaced: &mut DisplacedOutputs,
    mut land: impl FnMut(&dyn AnyOutput, Emit, &mut DisplacedOutputs),
) {
    for (emit, differs) in emits.drain(..).zip(differs) {
        if differs {
            land(&*outputs[emit.index as usize], emit, displaced);
        } else {
            displaced.push((emit.index, emit.value));
        }
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::task::{Context, Poll, Wake, Waker};

    use super::{AnyOutput, OutputCell, OutputComparator};
    use crate::api::options::Equals;
    use crate::engine::graph::node::ChangeSeq;
    use crate::engine::sync::AtomicUsize;

    /// A waker that counts its wakes, and those that came while the lock of `cell`'s streams was held.
    struct StreamLockProbe {
        cell: Arc<OutputCell<u32>>,
        wakes: AtomicUsize,
        locked: AtomicUsize,
    }

    impl Wake for StreamLockProbe {
        fn wake(self: Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::SeqCst);
            if self.cell.changes.is_locked() {
                self.locked.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    #[test]
    fn an_output_without_an_owning_comparator_pays_no_bytes_for_one() {
        assert_eq!(size_of::<OutputComparator<u32>>(), size_of::<Option<Equals<u32>>>());
    }

    #[test]
    fn an_outputs_change_wakes_its_streams_with_their_lock_released() {
        let cell: Arc<OutputCell<u32>> = Arc::new(OutputCell::new(0, Some(0), true, None));
        let mut stream: tokio::sync::watch::Receiver<ChangeSeq> =
            cell.changes.lock().get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe();
        let probe: Arc<StreamLockProbe> =
            Arc::new(StreamLockProbe { cell: cell.clone(), wakes: AtomicUsize::new(0), locked: AtomicUsize::new(0) });
        let waker: Waker = Waker::from(probe.clone());
        let mut changed = pin!(stream.changed());
        assert!(matches!(changed.as_mut().poll(&mut Context::from_waker(&waker)), Poll::Pending));
        cell.notify();
        assert_eq!(probe.wakes.load(Ordering::SeqCst), 1, "a change woke no stream");
        assert_eq!(probe.locked.load(Ordering::SeqCst), 0, "a stream was woken under the lock of the output's streams");
    }

    #[test]
    fn an_outputs_streams_end_with_their_lock_released() {
        let cell: Arc<OutputCell<u32>> = Arc::new(OutputCell::new(0, Some(0), true, None));
        let mut stream: tokio::sync::watch::Receiver<ChangeSeq> =
            cell.changes.lock().get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe();
        let probe: Arc<StreamLockProbe> =
            Arc::new(StreamLockProbe { cell: cell.clone(), wakes: AtomicUsize::new(0), locked: AtomicUsize::new(0) });
        let waker: Waker = Waker::from(probe.clone());
        let mut changed = pin!(stream.changed());
        assert!(matches!(changed.as_mut().poll(&mut Context::from_waker(&waker)), Poll::Pending));
        cell.release(false, None);
        assert_eq!(probe.wakes.load(Ordering::SeqCst), 1, "the end of the output's streams woke none");
        assert_eq!(probe.locked.load(Ordering::SeqCst), 0, "a stream was woken under the lock of the output's streams");
    }
}
