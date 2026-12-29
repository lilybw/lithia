// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The parts of a node's record, one type parameter per part of `node!`'s syntax: its chroma, inputs, outputs, body
//! and key. What a node is follows from which it has, as the record's constants (spec §4.5, §5).

use std::any::TypeId;
use std::sync::atomic::Ordering;

use crate::NodeValue;
use crate::access::sub_nodes::SubNode;
use crate::api::options::Equals;
use crate::engine::graph::async_block::{AsyncBlock, BlockCode};
use crate::engine::graph::chain::Chain;
use crate::engine::graph::ids::{AtomicBitsCell, NodeId, RunId, Stamp};
use crate::engine::graph::keyed::{self, Key, LoadGiven};
use crate::engine::graph::linked_fields::FieldsFailingWithTheHost;
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::node::{AnyNode, BodyAndComparator, BodyCode, BodySlot, Parents, WeakNodeRef};
use crate::engine::graph::outputs::OutputCells;
use crate::engine::graph::propagation_window::PropagationWindows;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::engine::value_cell::ValueCell;

/// A part a node may have or lack: `PartPresent` holds it, `PartAbsent` takes no bytes, and a part of the syntax that
/// holds itself, as `InputEdges` does, is present by its type; constant per type. `let edges = node.inputs.get();`
// `pub` where nothing outside the crate can name it: `KeyOption::RecordPart`, of the macro's surface, names it.
pub trait OptionalPart<T>: Send + 'static {
    /// Whether a record of this type has the part.
    fn is_present() -> bool
    where
        Self: Sized;
    /// The part `make` makes, or nothing for a record without it.
    fn made(make: impl FnOnce() -> T) -> Self
    where
        Self: Sized;
    /// The part, if the record has it.
    fn get(&self) -> Option<&T>;
    /// The part, if the record has it, to change.
    fn get_mut(&mut self) -> Option<&mut T>;
}

/// A part that follows the syntax's parts, present.
pub(crate) struct PartPresent<T>(pub(crate) T);

/// A part that follows the syntax's parts, absent: zero bytes.
pub(crate) struct PartAbsent;

impl<T: Send + 'static> OptionalPart<T> for PartPresent<T> {
    #[inline]
    fn is_present() -> bool {
        true
    }

    #[inline]
    fn made(make: impl FnOnce() -> T) -> Self {
        PartPresent(make())
    }

    #[inline]
    fn get(&self) -> Option<&T> {
        Some(&self.0)
    }

    #[inline]
    fn get_mut(&mut self) -> Option<&mut T> {
        Some(&mut self.0)
    }
}

impl<T> OptionalPart<T> for PartAbsent {
    #[inline]
    fn is_present() -> bool {
        false
    }

    #[inline]
    fn made(_make: impl FnOnce() -> T) -> Self {
        PartAbsent
    }

    #[inline]
    fn get(&self) -> Option<&T> {
        None
    }

    #[inline]
    fn get_mut(&mut self) -> Option<&mut T> {
        None
    }
}

/// Writes `OptionalPart<$part>` for a part of the syntax that holds itself, `$part`, and for its absence, `$absent`.
macro_rules! present_by_type {
    ($part:ty, $absent:ty) => {
        impl OptionalPart<$part> for $part {
            #[inline]
            fn is_present() -> bool {
                true
            }

            #[inline]
            fn made(make: impl FnOnce() -> $part) -> Self {
                make()
            }

            #[inline]
            fn get(&self) -> Option<&$part> {
                Some(self)
            }

            #[inline]
            fn get_mut(&mut self) -> Option<&mut $part> {
                Some(self)
            }
        }

        impl OptionalPart<$part> for $absent {
            #[inline]
            fn is_present() -> bool {
                false
            }

            #[inline]
            fn made(_make: impl FnOnce() -> $part) -> Self {
                Self
            }

            #[inline]
            fn get(&self) -> Option<&$part> {
                None
            }

            #[inline]
            fn get_mut(&mut self) -> Option<&mut $part> {
                None
            }
        }
    };
}

/// Whether a node's body is `async`, as `node!` writes it: `chroma::Sync` or `chroma::Async` (spec §3.1, §8).
pub(crate) mod chroma {
    /// A body that is not `async`, or no body: a run of it may take the fast path (spec §11.4 step 4).
    pub struct Sync;

    /// An `async` body or block: each run is a task of its own (spec §8).
    pub struct Async;
}

/// A node's chroma, `chroma::Sync` or `chroma::Async`. `fn runs_inline<C: ChromaPart>() -> bool { C::SYNC }`
pub(crate) trait ChromaPart: Send + Sync + 'static {
    /// Whether a body of this chroma runs to its end in one call.
    const SYNC: bool;
}

impl ChromaPart for chroma::Sync {
    const SYNC: bool = true;
}

impl ChromaPart for chroma::Async {
    const SYNC: bool = false;
}

/// The inputs of `node!(|a, b| …)`: the node's edges to its parents (spec §5, §7.2).
pub(crate) struct InputEdges {
    /// Strong references to the parents, one per parent node, in id order; taken on disposal.
    pub(crate) parents: Mutex<Option<Parents>>,
    /// Its edges, each a parent and the sub-node it reads of it, sorted; an edge's index is its position here, and a
    /// node reading three sub-nodes of one parent has three edges to it (spec §7.6).
    pub(crate) edges: Box<[Edge]>,
    /// Where its chain of single parents begins; fixed, as its parents are.
    pub(crate) chain_root: Chain,
}

/// An edge to a parent: the parent, and the sub-node of it read, its own value unless the dependency names another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Edge {
    pub(crate) parent: NodeId,
    pub(crate) sub_node: SubNode,
}

/// No inputs: a source.
pub(crate) struct NoInputs;

present_by_type!(InputEdges, NoInputs);

/// A node's inputs, `InputEdges` or `NoInputs`. `fn derived<I: InputsPart>() -> bool { I::is_present() }`
pub(crate) trait InputsPart: OptionalPart<InputEdges> + Sync {}

impl<T: OptionalPart<InputEdges> + Sync> InputsPart for T {}

/// The named outputs of a host-node: each output's cell, which holds its value and its change stamp, and the stamp of
/// the host-node's own value, a sub-node apart from its outputs (spec §3.7, §7.6).
pub(crate) struct NamedOutputs {
    pub(crate) own: AtomicBitsCell<Stamp>,
    pub(crate) cells: OutputCells,
}

/// No named outputs.
pub(crate) struct NoOutputs;

present_by_type!(NamedOutputs, NoOutputs);

/// A node's outputs, `NamedOutputs` or `NoOutputs`, alone or as `OutputsBesideLinkedFields`.
pub(crate) trait OutputsPart: OptionalPart<NamedOutputs> + Sync {
    /// The fields that are nodes of their own and fail with the node, where it may have any (spec §9.2).
    #[inline]
    fn fields_failing_with_the_host(&self) -> Option<&FieldsFailingWithTheHost> {
        None
    }
}

impl OutputsPart for NamedOutputs {}
impl OutputsPart for NoOutputs {}

/// A derived node's body and the value it makes: the value, the comparator and the code, behind the lock a run start
/// takes once (spec §6.4, §11.4 step 1).
// In the order written, as `NoBody` is: a typed handle reads the value in place, whichever the body is.
#[repr(C)]
pub(crate) struct BodyAndValue<K: NodeValue> {
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    pub(crate) value: ValueCell<K>,
    pub(crate) code: Mutex<BodyAndComparator<K>>,
}

/// No body, as in `node!(value)` and a source host-node: a value and its comparator, which a reclaiming creation may
/// replace (spec §3.1, §10.1, Keyed nodes).
#[repr(C)]
pub(crate) struct NoBody<K: NodeValue> {
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    pub(crate) value: ValueCell<K>,
    pub(crate) equals: Mutex<Option<Equals<K>>>,
}

/// What a body runs, replaced whole: by a keyed refresh's, or by its default, no code, where it stops for good.
pub(crate) trait ReplacedCode: Default + Send + 'static {
    /// What of it drops off the protocol (spec §10.3).
    type Dropped: Send + 'static;
    /// Ends what it held that ends at once, with no lock held; returns what is left of it to drop, if anything.
    fn stop(self) -> Option<Self::Dropped>;
    /// Whether a node made with it is `Pending` until a run gives it a value.
    fn begins_pending(&self) -> bool;
    /// What the loads it hands over are made of, for its keyed node to keep (spec §4.7).
    fn take_loads_given(&mut self) -> Vec<LoadGiven> {
        Vec::new()
    }
}

impl<K: NodeValue> ReplacedCode for BodySlot<K> {
    type Dropped = BodyCode<K>;

    fn stop(self) -> Option<BodyCode<K>> {
        self
    }

    fn begins_pending(&self) -> bool {
        true
    }
}

impl ReplacedCode for () {
    type Dropped = ();

    fn stop(self) -> Option<()> {
        None
    }

    fn begins_pending(&self) -> bool {
        false
    }
}

/// A node's body, `BodyAndValue<K>`, `AsyncBlock<K>` or `NoBody<K>`, and its value type.
/// `fn runs<B: BodyPart>() -> bool { B::HAS_BODY }`
pub(crate) trait BodyPart: Send + Sync + 'static {
    type Value: NodeValue;
    /// What it runs: a derived node's code, an async source's block, or nothing.
    type Code: ReplacedCode;
    /// Whether it has code: only a node with a body runs, and has a run state.
    const HAS_BODY: bool;
    /// The node's run id as it is made: its block's, for an async source, and else none until a run starts.
    const RUN_AT_CREATION: RunId;
    /// How far into it the value stands: at its start, for every body.
    const VALUE_OFFSET: usize;
    /// The nodes its body may write: only a node with a body writes (spec §7.4).
    type WriteTargets: OptionalPart<WriteTargets> + Sync;
    fn new(value: Self::Value, code: Self::Code, equals: Option<Equals<Self::Value>>) -> Self;
    /// Starts a run of `node`, this body's, which enters `Pending`: what the run takes, or `None` if nothing is left
    /// to run.
    fn start(&self, node: &dyn AnyNode) -> Option<StartedRun<Self::Value>>;
    fn value(&self) -> &ValueCell<Self::Value>;
    /// The current comparator, if the node has one.
    fn comparator(&self) -> Option<Equals<Self::Value>>;
    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    fn adopt_equals(&self, equals: Option<Equals<Self::Value>>) -> Option<Equals<Self::Value>>;
    /// Puts `code` in the place of its own, `node`'s; a block takes its node's run id along, and the load the node
    /// awaited, which goes to `dropped`. Returns what it replaced, to stop once no lock is held.
    #[must_use = "replaced code is stopped once no lock is held"]
    fn replace_code(&self, node: &dyn AnyNode, code: Self::Code, dropped: &mut DroppedLoads) -> Self::Code;
    /// Its block, for an async source.
    fn async_block(&self) -> Option<&AsyncBlock<Self::Value>>;
    /// Its comparator and code, taken as the node is freed.
    fn take_all(&mut self) -> (Option<Equals<Self::Value>>, Self::Code);
}

/// Replaces `current` with a reclaiming creation's comparator if there is one; returns what it replaced, or the new
/// one unused.
pub(super) fn adopt_into<K: NodeValue>(
    current: &mut Option<Equals<K>>,
    equals: Option<Equals<K>>,
) -> Option<Equals<K>> {
    let equals: Equals<K> = equals?;
    match current.as_mut() {
        Some(current) => Some(std::mem::replace(current, equals)),
        None => Some(equals),
    }
}

/// What a run takes of its node as it starts: its id, its code, the comparator its items are compared by, and the
/// propagation windows whose writes by its node's lineage it leaves alone (spec §7.4).
pub(crate) struct StartedRun<K: NodeValue> {
    pub(crate) id: RunId,
    pub(crate) code: StartedCode<K>,
    pub(crate) equals: Option<Equals<K>>,
    pub(crate) left_alone: PropagationWindows,
}

/// The code of a started run: a copy of a derived node's, or an async source's block itself.
pub(crate) enum StartedCode<K: NodeValue> {
    Body(BodyCode<K>),
    Block(BlockCode<K>),
}

impl<K: NodeValue> BodyPart for BodyAndValue<K> {
    type Value = K;
    type Code = BodySlot<K>;
    const HAS_BODY: bool = true;
    const RUN_AT_CREATION: RunId = RunId::NONE;
    const VALUE_OFFSET: usize = std::mem::offset_of!(Self, value);
    type WriteTargets = PartPresent<WriteTargets>;

    #[inline]
    fn new(value: K, body: BodySlot<K>, equals: Option<Equals<K>>) -> Self {
        BodyAndValue { value: ValueCell::new(Some(value)), code: Mutex::new(BodyAndComparator { body, equals }) }
    }

    fn start(&self, node: &dyn AnyNode) -> Option<StartedRun<K>> {
        let held: MutexGuard<'_, BodyAndComparator<K>> = self.code.lock();
        let code: StartedCode<K> = StartedCode::Body(held.body.clone()?);
        // Before `Pending`: a load of the run before that lands after it leaves the wait, which is this run's.
        let id: RunId = node.scheduling().current_run.advance(Ordering::SeqCst);
        node.body_begins();
        Some(StartedRun { id, code, equals: held.equals.clone(), left_alone: Vec::new() })
    }

    #[inline]
    fn value(&self) -> &ValueCell<K> {
        &self.value
    }

    fn comparator(&self) -> Option<Equals<K>> {
        self.code.lock().equals.clone()
    }

    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        let mut code: MutexGuard<'_, BodyAndComparator<K>> = self.code.lock();
        adopt_into(&mut code.equals, equals)
    }

    fn replace_code(&self, _node: &dyn AnyNode, code: BodySlot<K>, _dropped: &mut DroppedLoads) -> BodySlot<K> {
        std::mem::replace(&mut self.code.lock().body, code)
    }

    #[inline]
    fn async_block(&self) -> Option<&AsyncBlock<K>> {
        None
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, BodySlot<K>) {
        let code: &mut BodyAndComparator<K> = self.code.get_mut();
        (code.equals.take(), code.body.take())
    }
}

impl<K: NodeValue> BodyPart for NoBody<K> {
    type Value = K;
    type Code = ();
    const HAS_BODY: bool = false;
    const RUN_AT_CREATION: RunId = RunId::NONE;
    const VALUE_OFFSET: usize = std::mem::offset_of!(Self, value);
    type WriteTargets = PartAbsent;

    #[inline]
    fn new(value: K, (): (), equals: Option<Equals<K>>) -> Self {
        NoBody { value: ValueCell::new(Some(value)), equals: Mutex::new(equals) }
    }

    fn start(&self, _node: &dyn AnyNode) -> Option<StartedRun<K>> {
        None
    }

    #[inline]
    fn value(&self) -> &ValueCell<K> {
        &self.value
    }

    fn comparator(&self) -> Option<Equals<K>> {
        self.equals.lock().clone()
    }

    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        adopt_into(&mut self.equals.lock(), equals)
    }

    fn replace_code(&self, _node: &dyn AnyNode, (): (), _dropped: &mut DroppedLoads) {}

    #[inline]
    fn async_block(&self) -> Option<&AsyncBlock<K>> {
        None
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, ()) {
        (self.equals.get_mut().take(), ())
    }
}

/// `.keyed(…)`: the node's key, and what a reclaiming creation is compared against (spec §10.1, Keyed nodes).
// `pub` where nothing outside the crate can name it: `KeyOption::RecordPart`, of the macro's surface, names it.
pub struct KeyAndCapturedInputs {
    /// The `key` option's value; set at creation, taken only as the node is freed.
    pub(crate) key: Option<Key>,
    /// What its body last captured, to compare a reclaiming creation against.
    pub(crate) captured: Mutex<Option<keyed::CapturedComparisonInputs>>,
    /// What its maker gave it last, to compare a reclaiming creation's values against.
    pub(crate) last_given: Mutex<keyed::LastGivenValues>,
    /// The value type, which a reclaiming creation's must match.
    pub(crate) value_type: TypeId,
}

impl KeyAndCapturedInputs {
    /// Lets go of what a reclaiming creation would be compared against, off the protocol: it may carry user drop glue.
    pub(crate) fn let_go_of_kept(&self, runtime: Option<&tokio::runtime::Handle>) {
        let captured: Option<keyed::CapturedComparisonInputs> = self.captured.lock().take();
        if let Some(captured) = captured {
            captured.release(runtime);
        }
        let given: keyed::LastGivenValues = std::mem::take(&mut *self.last_given.lock());
        if !given.is_empty() {
            crate::engine::lifetime::drops::drop_later(given, runtime);
        }
    }
}

/// Not keyed.
// `pub` where nothing outside the crate can name it, as `KeyAndCapturedInputs` is.
pub struct NotKeyed;

present_by_type!(KeyAndCapturedInputs, NotKeyed);

/// A node's key, `KeyAndCapturedInputs` or `NotKeyed`.
pub(crate) trait KeyedPart: OptionalPart<KeyAndCapturedInputs> + Sync {}

impl<T: OptionalPart<KeyAndCapturedInputs> + Sync> KeyedPart for T {}

/// The nodes a node's body may write (spec §7.4).
pub(crate) struct WriteTargets(pub(crate) Box<[WeakNodeRef]>);
