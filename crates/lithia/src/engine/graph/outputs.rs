// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs' cells: sub-nodes a host-node's body feeds through `emit`, each with a value, a state and an error of its own
//! (spec §3.7, §7.6).

use std::any::{Any, TypeId};
use std::sync::Arc;

use tokio::runtime::Handle;

use crate::api::options::disposed::Disposed;
use crate::api::options::resilience::{self, Resilience};
use crate::api::options::{Equals, Policies};
use crate::api::value::NodeValue;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::keyed::LastGiven;
use crate::engine::graph::lifetime::OutputLifetime;
use crate::engine::graph::node::{ChangeSender, NodeRef};
use crate::engine::graph::parts::adopt_into;
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::visible_state::{VisibleState, phase};
use crate::engine::sync::Mutex;
use crate::engine::value_cell::ValueCell;
use crate::{Ref, Site};

/// An emitted value, before it lands in its output.
pub(crate) type AnyValue = Arc<dyn Any + Send + Sync>;

/// What a keyed creation compares of an output with that of a node it may reclaim (spec §10.1, Keyed nodes).
#[doc(hidden)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OutputShape {
    pub(crate) value_type: TypeId,
    pub(crate) resilience: Resilience,
    pub(crate) disposed: Disposed,
}

/// An output's comparator: a closure stands behind a lock, for a keyed creation to replace it and for freeing to take
/// it from a cell a handle holds.
enum OutputComparator<T: NodeValue> {
    /// None, or one its type decides, which every creation at its site brings alike.
    Fixed(Option<Equals<T>>),
    /// An `equals` closure, until its host-node is freed (spec §10.3).
    Replaceable(Box<Mutex<Option<Equals<T>>>>),
}

impl<T: NodeValue> OutputComparator<T> {
    fn new(equals: Option<Equals<T>>) -> OutputComparator<T> {
        match equals {
            Some(equals) if equals.is_closure() => OutputComparator::Replaceable(Box::new(Mutex::new(Some(equals)))),
            equals => OutputComparator::Fixed(equals),
        }
    }
}

/// One output's cell: its value in an `Arc` of its own, its comparator, and what it shows, as any node does (spec §3.7
/// rules 1, 3, 5).
pub(crate) struct OutputCell<T: NodeValue> {
    pub(crate) value: ValueCell<T>,
    equals: OutputComparator<T>,
    /// Its state, error and streams, the load it awaits, and the stamp of its last change, as its version.
    pub(crate) visible_state: VisibleState,
    pub(crate) index: u32,
    /// The output's own identity, as its handles' `id()` gives it: a node to whoever uses it (spec §3.7 rule 1).
    pub(crate) id: NodeId,
    pub(crate) site: &'static Site,
    /// Whether it fails with its host-node (spec §9.2).
    resilience: Resilience,
    /// What its readers see once it is disposed (spec §10.5).
    pub(crate) disposed: Disposed,
    lifetime: OutputLifetime,
}

impl<T: NodeValue> OutputCell<T> {
    /// The cell of the output at `index`, `Pending` until something gives it a value: until then it holds `init`, with which
    /// the first value compares as any other does (spec §3.7 rules 3, 5, §6.4).
    pub(crate) fn new(
        index: u32,
        site: &'static Site,
        init: Option<T>,
        equals: Option<Equals<T>>,
        policies: Policies,
    ) -> OutputCell<T> {
        OutputCell {
            value: ValueCell::new(init),
            equals: OutputComparator::new(equals),
            visible_state: VisibleState::of_an_output(),
            index,
            id: crate::engine::graph::ids::next_node_id(),
            site,
            resilience: policies.resilience,
            disposed: policies.disposed,
            lifetime: OutputLifetime::default(),
        }
    }

    /// Whether `next` differs from the current value, the output's `init` until something gives it another; where there is
    /// none, it does.
    pub(crate) fn differs(&self, current: Option<&Ref<T>>, next: &T) -> bool {
        let Some(current) = current else { return true };
        // A copy, so the comparator runs unlocked; the slot keeps its own, as no comparison overlaps freeing.
        let copy: Option<Equals<T>>;
        let equals: Option<&Equals<T>> = match &self.equals {
            OutputComparator::Fixed(equals) => equals.as_ref(),
            OutputComparator::Replaceable(slot) => {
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
        // Compared where it is: a comparator that panics leaves it with the caller (spec §10.3).
        if next.as_ref().is_some_and(|value: &T| !self.differs(current.as_ref(), value)) {
            // A word's value needs no dropping off the protocol.
            let refused: Option<T> = next.take().filter(|_: &T| !crate::engine::value_cell::is_word::<T>());
            return (None, refused.map(Arc::new));
        }
        drop(current);
        let (previous, taken): (Option<Arc<T>>, Stamp) = self.value.replace_then(next.take(), stamp);
        (Some(taken), previous)
    }

    /// Lands `next`, found to differ already, in the box an emit made it in; its stamp and the value it displaced.
    fn land_shared(&self, next: Arc<T>, stamp: impl FnOnce() -> Stamp) -> (Option<Arc<T>>, Stamp) {
        self.value.replace_shared_then(next, stamp)
    }

    /// Its value, taken out: a source host-node's own, once its creation run has ended (spec §3.7 rule 4).
    pub(crate) fn take_value(&self) -> Option<T> {
        self.value.take()
    }

    /// Takes a keyed creation's comparator, if it brings one, and drops the one it replaces (spec §10.1, Keyed nodes).
    pub(crate) fn adopt_comparator(&self, equals: Option<Equals<T>>, runtime: Option<&Handle>) {
        let unused: Option<Equals<T>> = match &self.equals {
            OutputComparator::Fixed(_) => equals,
            OutputComparator::Replaceable(slot) => adopt_into(&mut slot.lock(), equals),
        };
        if let Some(unused) = unused {
            unused.release(runtime);
        }
    }

    /// The `equals` closure it was given, taken out.
    fn take_comparator(&self) -> Option<Equals<T>> {
        match &self.equals {
            OutputComparator::Fixed(_) => None,
            OutputComparator::Replaceable(slot) => slot.lock().take(),
        }
    }

    /// Wakes the output's change streams.
    pub(crate) fn notify(&self) {
        crate::engine::graph::node::wake_streams(&self.visible_state.changes);
    }
}

/// An output's cell of any value type, as its host-node holds it.
pub(crate) trait AnyOutput: Send + Sync + 'static {
    /// The cell as `Any`, to recover its value type.
    fn into_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
    /// Whether landing the emitted `value` would change the output, by its comparator (spec §6.4).
    fn differs_any(&self, value: &AnyValue) -> bool;
    /// Lands an emitted value `differs_any` found to change the output, stamped with `stamp` before any reader can see
    /// it; the stamp, and the value it displaced, if any.
    fn land_any(&self, value: AnyValue, stamp: &dyn Fn() -> Stamp) -> (Stamp, Option<AnyValue>);
    /// Drops a value `land_any` displaced, off the protocol where its drop may run user code.
    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>);
    /// The body that ran in the call which makes the host-node has ended: the output shows what it emitted, and is
    /// `Pending` where it emitted none or handed a load over (spec §3.7 rule 5).
    fn settle_at_creation(&self);
    /// What its host-node's maker gives it as the host-node is made: its value, or nothing yet.
    fn first_given(&self) -> LastGiven;
    /// Wakes the output's change streams.
    fn notify(&self);
    /// What the output shows.
    fn visible_state(&self) -> &VisibleState;
    /// The output's own identity (spec §5.1).
    fn id(&self) -> crate::engine::graph::ids::NodeId;
    /// The output's own site (spec §4.3).
    fn site(&self) -> &'static Site;
    /// What its readers see once it is disposed (spec §10.5).
    fn disposed(&self) -> Disposed;
    /// Whether it fails as its host-node does, by its `resilience`: one that withstands less than every failure does,
    /// having one host-node (spec §9.2).
    fn fails_with_the_host(&self) -> bool;
    /// What a keyed creation compares of it (spec §10.1, Keyed nodes).
    fn shape(&self) -> OutputShape;
    /// Hands the output in its place on `node`, which a keyed creation reclaimed, what was brought for a new one: its
    /// comparator and the value emitted to it, if any (spec §10.1, Keyed nodes).
    fn hand_over_to(&self, node: &NodeRef);
    /// Its outside handles, and whether it blocks its readers (spec §10.2).
    fn lifetime(&self) -> &OutputLifetime;
    /// Ends the output's streams, at its disposal or freeing.
    fn end_streams(&self);
    /// Drops the output's value off the protocol.
    fn release_value(&self, runtime: Option<&Handle>);
    /// Drops an `equals` closure, off the protocol where it owns data, as its host-node is freed (spec §10.3).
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
        self.differs(self.value.load().as_ref(), value)
    }

    fn land_any(&self, value: AnyValue, stamp: &dyn Fn() -> Stamp) -> (Stamp, Option<AnyValue>) {
        // The emit's box is the output's from now on: it is not unwrapped and boxed again.
        let value: Arc<T> = match value.downcast::<T>() {
            Ok(value) => value,
            Err(_) => panic!("lithia: an emit of output {} has the wrong type", self.index),
        };
        let (previous, taken): (Option<Arc<T>>, Stamp) = self.land_shared(value, stamp);
        (taken, previous.map(|previous: Arc<T>| -> AnyValue { previous }))
    }

    fn drop_displaced(&self, value: AnyValue, runtime: Option<&Handle>) {
        if let Ok(value) = value.downcast::<T>() {
            crate::engine::lifetime::drops::drop_value(value, runtime);
        }
    }

    fn settle_at_creation(&self) {
        if self.value.load().is_none() {
            panic!("lithia: output {} was neither emitted by its body nor given an init", self.index);
        }
        // Nothing reads it yet, so no stream is woken for the stamp this takes.
        let _: Stamp = self.visible_state.stabilize(self.disposed.0);
    }

    fn notify(&self) {
        OutputCell::notify(self);
    }

    fn visible_state(&self) -> &VisibleState {
        &self.visible_state
    }

    fn id(&self) -> crate::engine::graph::ids::NodeId {
        self.id
    }

    fn site(&self) -> &'static Site {
        self.site
    }

    fn disposed(&self) -> Disposed {
        self.disposed
    }

    fn fails_with_the_host(&self) -> bool {
        self.resilience != resilience::COMPLETE
    }

    fn shape(&self) -> OutputShape {
        OutputShape { value_type: TypeId::of::<T>(), resilience: self.resilience, disposed: self.disposed }
    }

    fn first_given(&self) -> LastGiven {
        let phase: u32 = self.visible_state.phase();
        match self.value.load() {
            // A load is noted by what it is made of, which its cell does not hold.
            Some(value) if phase & (phase::PENDING | phase::HOLDS_LOAD) == 0 => LastGiven::Value(Arc::new(value)),
            // Its `init`, or nothing at all.
            _ => LastGiven::Nothing,
        }
    }

    fn hand_over_to(&self, node: &NodeRef) {
        let output: Arc<OutputCell<T>> = typed_cell(node.outputs(), self.index);
        output.adopt_comparator(self.take_comparator(), node.identity().runtime());
        if let Some(value) = self.take_value() {
            ValueLocation::Output(node.clone(), output).give(value);
        }
    }

    fn lifetime(&self) -> &OutputLifetime {
        &self.lifetime
    }

    fn end_streams(&self) {
        // Dropped with the lock released, as ending the streams wakes their tasks (spec §11.4 step 1).
        for streams in [&self.visible_state.changes, &self.visible_state.stamps.watchers] {
            let sender: Option<ChangeSender> = streams.lock().take();
            drop(sender);
        }
    }

    fn release_value(&self, runtime: Option<&Handle>) {
        if let Some(value) = self.value.replace(None) {
            crate::engine::lifetime::drops::drop_value(value, runtime);
        }
    }

    fn release_comparator(&self, runtime: Option<&Handle>) {
        if let Some(equals) = self.take_comparator() {
            equals.release(runtime);
        }
    }
}

/// A host-node's outputs, in the order it declares them.
pub(crate) type OutputCells = Box<[Arc<dyn AnyOutput>]>;

/// `AnyOutput::settle_at_creation` of each of `outputs`.
pub(crate) fn settle_at_creation(outputs: &[Arc<dyn AnyOutput>]) {
    outputs.iter().for_each(|cell: &Arc<dyn AnyOutput>| cell.settle_at_creation());
}

/// Drops the first values of `outputs`, declared for a node that a keyed creation reclaims instead: its own keep what they
/// have, so what these hold from now on was emitted (spec §10.1, Keyed nodes).
pub(crate) fn drop_first_values(outputs: &[Arc<dyn AnyOutput>], runtime: Option<&Handle>) {
    outputs.iter().for_each(|cell: &Arc<dyn AnyOutput>| cell.release_value(runtime));
}

/// The typed cell of the output at `index` among `outputs`.
pub(crate) fn typed_cell<T: NodeValue>(outputs: &[Arc<dyn AnyOutput>], index: u32) -> Arc<OutputCell<T>> {
    let cell: Arc<dyn AnyOutput> =
        outputs.get(index as usize).unwrap_or_else(|| panic!("lithia: no output {index} on this host-node")).clone();
    match cell.into_any().downcast::<OutputCell<T>>() {
        Ok(cell) => cell,
        Err(_) => panic!("lithia: output {index} has another value type"),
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
    use crate::api::options::{Equals, Policies};
    use crate::engine::fixtures::SITE;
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
            if self.cell.visible_state.changes.is_locked() {
                self.locked.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    #[test]
    fn an_output_without_an_equals_closure_pays_no_bytes_for_one() {
        assert_eq!(size_of::<OutputComparator<u32>>(), size_of::<Option<Equals<u32>>>());
    }

    #[test]
    fn an_outputs_change_wakes_its_streams_with_their_lock_released() {
        let cell: Arc<OutputCell<u32>> = Arc::new(OutputCell::new(0, &SITE, Some(0), None, Policies::new()));
        let mut stream: tokio::sync::watch::Receiver<ChangeSeq> =
            cell.visible_state.changes.lock().get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe();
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
        let cell: Arc<OutputCell<u32>> = Arc::new(OutputCell::new(0, &SITE, Some(0), None, Policies::new()));
        let mut stream: tokio::sync::watch::Receiver<ChangeSeq> =
            cell.visible_state.changes.lock().get_or_insert_with(|| tokio::sync::watch::channel(0).0).subscribe();
        let probe: Arc<StreamLockProbe> =
            Arc::new(StreamLockProbe { cell: cell.clone(), wakes: AtomicUsize::new(0), locked: AtomicUsize::new(0) });
        let waker: Waker = Waker::from(probe.clone());
        let mut changed = pin!(stream.changed());
        assert!(matches!(changed.as_mut().poll(&mut Context::from_waker(&waker)), Poll::Pending));
        cell.end_streams();
        assert_eq!(probe.wakes.load(Ordering::SeqCst), 1, "the end of the output's streams woke none");
        assert_eq!(probe.locked.load(Ordering::SeqCst), 0, "a stream was woken under the lock of the output's streams");
    }
}
