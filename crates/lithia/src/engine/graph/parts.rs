// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The parts of a node's record, one type parameter per part of `node!`'s syntax: its chroma, inputs, outputs, body
//! and key. What a node is follows from which it has, as the record's constants (spec §4.5, §5).

use std::any::TypeId;
use std::sync::Arc;

use crate::NodeValue;
use crate::access::sub_nodes::SubNode;
use crate::api::options::Equals;
use crate::engine::graph::header::{Chain, HeaderInit, HeaderRecord};
use crate::engine::graph::ids::{AtomicBitsCell, NodeId, Stamp};
use crate::engine::graph::keyed::{self, Key};
use crate::engine::graph::node::{BodyAndComparator, BodySlot, Node, Parents, TypedNodeRef, WeakNodeRef};
use crate::engine::graph::outputs::OutputCells;
use crate::engine::graph::scheduling::{RunSchedule, SchedulingState, SchedulingStateRecord};
use crate::engine::lifetime::drops;
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::engine::value_cell::ValueCell;
use tokio::runtime::Handle;

/// A part a node may have or lack: `PartPresent` holds it, `PartAbsent` takes no bytes, and a part of the syntax that
/// holds itself, as `InputEdges` does, is present by its type; constant per type. `let edges = tail.inputs.get();`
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
    pub(crate) struct Sync;

    /// An `async` body or block: each run is a task of its own (spec §8).
    pub(crate) struct Async;
}

/// A node's chroma, `chroma::Sync` or `chroma::Async`. `fn runs_inline<C: ChromaPart>() -> bool { C::SYNC }`
pub(crate) trait ChromaPart: Send + Sync + 'static {
    /// Whether a body of this chroma runs to its end in one call.
    const SYNC: bool;
    /// An async source's block part, given the node's inputs: present for an `async` body without inputs alone.
    type Block<I: InputsPart>: OptionalPart<AsyncBlock> + Sync;
}

impl ChromaPart for chroma::Sync {
    const SYNC: bool = true;
    type Block<I: InputsPart> = PartAbsent;
}

impl ChromaPart for chroma::Async {
    const SYNC: bool = false;
    type Block<I: InputsPart> = I::BlockOfAsyncBody;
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
pub(crate) trait InputsPart: OptionalPart<InputEdges> + Sync {
    /// The block part of an `async` body with these inputs: an async source's, without inputs alone.
    type BlockOfAsyncBody: OptionalPart<AsyncBlock> + Sync;
}

impl InputsPart for InputEdges {
    type BlockOfAsyncBody = PartAbsent;
}

impl InputsPart for NoInputs {
    type BlockOfAsyncBody = PartPresent<AsyncBlock>;
}

/// The named outputs of a host-node: each output's cell, which holds its value and its change stamp, and the stamp of
/// the host-node's own value, a sub-node apart from its outputs (spec §3.7, §7.6).
pub(crate) struct NamedOutputs {
    pub(crate) own: AtomicBitsCell<Stamp>,
    pub(crate) cells: OutputCells,
}

/// No named outputs.
pub(crate) struct NoOutputs;

present_by_type!(NamedOutputs, NoOutputs);

/// A node's outputs, `NamedOutputs` or `NoOutputs`.
pub(crate) trait OutputsPart: OptionalPart<NamedOutputs> + Sync {}

impl<T: OptionalPart<NamedOutputs> + Sync> OutputsPart for T {}

/// `node!`'s body and the value it makes: the value, the comparator and the code, behind the lock a run start takes
/// once (spec §6.4, §11.4 step 1).
pub(crate) struct BodyAndValue<K: NodeValue> {
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    pub(crate) value: ValueCell<K>,
    pub(crate) code: Mutex<BodyAndComparator<K>>,
}

/// No body, as in `node!(value)` and a source host-node: a value and its comparator, which a reclaiming creation may
/// replace (spec §3.1, §10.1, Keyed nodes).
pub(crate) struct NoBody<K: NodeValue> {
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    pub(crate) value: ValueCell<K>,
    pub(crate) equals: Mutex<Option<Equals<K>>>,
}

/// A node's body, `Body<K>` or `NoBody<K>`, and its value type. `fn value<B: BodyPart>(b: &B) -> bool { … }`
pub(crate) trait BodyPart: Send + Sync + 'static {
    type Value: NodeValue;
    /// Its run state: only a node with a body runs.
    type RunState: OptionalPart<RunSchedule>;
    /// The nodes its body may write: only a node with a body writes (spec §7.4).
    type WriteTargets: OptionalPart<WriteTargets> + Sync;
    fn new(value: Self::Value, body: BodySlot<Self::Value>, equals: Option<Equals<Self::Value>>) -> Self;
    fn value(&self) -> &ValueCell<Self::Value>;
    /// The current comparator, if the node has one.
    fn comparator(&self) -> Option<Equals<Self::Value>>;
    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    fn adopt_equals(&self, equals: Option<Equals<Self::Value>>) -> Option<Equals<Self::Value>>;
    /// Its code and comparator, behind the lock a run start takes once, for a node with a body.
    fn code(&self) -> Option<&Mutex<BodyAndComparator<Self::Value>>>;
    /// Its comparator and code, taken as the node is freed.
    fn take_all(&mut self) -> (Option<Equals<Self::Value>>, BodySlot<Self::Value>);
}

/// Replaces `current` with a reclaiming creation's comparator if there is one; returns what it replaced, or the new
/// one unused.
fn adopt_into<K: NodeValue>(current: &mut Option<Equals<K>>, equals: Option<Equals<K>>) -> Option<Equals<K>> {
    let equals: Equals<K> = equals?;
    match current.as_mut() {
        Some(current) => Some(std::mem::replace(current, equals)),
        None => Some(equals),
    }
}

impl<K: NodeValue> BodyPart for BodyAndValue<K> {
    type Value = K;
    type RunState = PartPresent<RunSchedule>;
    type WriteTargets = PartPresent<WriteTargets>;

    #[inline]
    fn new(value: K, body: BodySlot<K>, equals: Option<Equals<K>>) -> Self {
        BodyAndValue { value: ValueCell::new(Some(value)), code: Mutex::new(BodyAndComparator { body, equals }) }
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

    #[inline]
    fn code(&self) -> Option<&Mutex<BodyAndComparator<K>>> {
        Some(&self.code)
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, BodySlot<K>) {
        let code: &mut BodyAndComparator<K> = self.code.get_mut();
        (code.equals.take(), code.body.take())
    }
}

impl<K: NodeValue> BodyPart for NoBody<K> {
    type Value = K;
    type RunState = PartAbsent;
    type WriteTargets = PartAbsent;

    #[inline]
    fn new(value: K, body: BodySlot<K>, equals: Option<Equals<K>>) -> Self {
        debug_assert!(body.is_none(), "lithia: code for a node without a body");
        NoBody { value: ValueCell::new(Some(value)), equals: Mutex::new(equals) }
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

    #[inline]
    fn code(&self) -> Option<&Mutex<BodyAndComparator<K>>> {
        None
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, BodySlot<K>) {
        (self.equals.get_mut().take(), None)
    }
}

/// `.keyed(…)`: the node's key, and what a reclaiming creation is compared against (spec §10.1, Keyed nodes).
// `pub` where nothing outside the crate can name it: `KeyOption::RecordPart`, of the macro's surface, names it.
pub struct KeyAndCapturedInputs {
    /// The `key` option's value; set at creation, taken only as the node is freed.
    pub(crate) key: Option<Key>,
    /// What its body last captured, to compare a reclaiming creation against.
    pub(crate) captured: Mutex<Option<keyed::CapturedComparisonInputs>>,
    /// The value type, which a reclaiming creation's must match.
    pub(crate) value_type: TypeId,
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

/// What an async source keeps of its block beside its code (spec §4.2, §8).
pub(crate) struct AsyncBlock {
    /// The lease of the block's `move` captures, ended once the block stops for good.
    pub(crate) lease: Mutex<Option<SharedLease>>,
}

/// The parts that end a node's header, one parameter per part of `node!`'s syntax, with the parts that follow from
/// them, its scheduling lock last (spec §4.5, §5, §11.4 step 1).
pub(crate) struct HeaderParts<
    Chroma: ChromaPart,
    Inputs: InputsPart,
    Outputs: OutputsPart,
    Body: BodyPart,
    Keyed: KeyedPart,
> {
    pub(crate) inputs: Inputs,
    pub(crate) outputs: Outputs,
    pub(crate) keyed: Keyed,
    pub(crate) write_targets: Body::WriteTargets,
    pub(crate) block: Chroma::Block<Inputs>,
    /// Its value, its comparator and the code it runs, if it has a body.
    pub(crate) body: Body,
    /// The node's scheduling lock, whose state ends in its run state.
    pub(crate) scheduling: Mutex<SchedulingStateRecord<Body::RunState>>,
}

/// The parts that end a header, whichever they are: what `Header` reaches them through.
pub(crate) trait HeaderTail: Send + Sync + 'static {
    fn scheduling(&self) -> &Mutex<SchedulingState>;
    fn sched_mut(&mut self) -> &mut SchedulingState;
    /// Its edges to its parents, for a node with inputs.
    fn inputs(&self) -> Option<&InputEdges>;
    /// Whether it has a body, which runs: a node without one is a plain source.
    fn has_body(&self) -> bool;
    /// Whether its body runs to its end in one call, so its runs may take the fast path (spec §11.4, step 4).
    fn body_is_sync(&self) -> bool;
    /// Whether it has named outputs: it is a host-node (spec §3.7).
    fn has_outputs(&self) -> bool;
    /// Its outputs, for a host-node.
    fn outputs(&self) -> Option<&NamedOutputs>;
    /// The nodes its body may write; none for a node without a body.
    fn write_targets(&self) -> &[WeakNodeRef];
    fn block(&self) -> Option<&AsyncBlock>;
    /// A keyed node's key (spec §10.1, Keyed nodes).
    fn keyed(&self) -> Option<&KeyAndCapturedInputs>;
    /// Releases what a freed node's parts hold that may carry user drop glue, the body last, which takes `runtime`
    /// (spec §10.3).
    fn free(&mut self, runtime: Option<Handle>);
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> HeaderTail
    for HeaderParts<Chroma, Inputs, Outputs, Body, Keyed>
{
    #[inline]
    fn scheduling(&self) -> &Mutex<SchedulingState> {
        &self.scheduling
    }

    #[inline]
    fn sched_mut(&mut self) -> &mut SchedulingState {
        self.scheduling.get_mut()
    }

    #[inline]
    fn inputs(&self) -> Option<&InputEdges> {
        self.inputs.get()
    }

    #[inline]
    fn has_body(&self) -> bool {
        <Body::RunState as OptionalPart<RunSchedule>>::is_present()
    }

    #[inline]
    fn body_is_sync(&self) -> bool {
        Chroma::SYNC && <Body::RunState as OptionalPart<RunSchedule>>::is_present()
    }

    #[inline]
    fn has_outputs(&self) -> bool {
        self.outputs.get().is_some()
    }

    #[inline]
    fn outputs(&self) -> Option<&NamedOutputs> {
        self.outputs.get()
    }

    #[inline]
    fn write_targets(&self) -> &[WeakNodeRef] {
        self.write_targets.get().map_or(&[], |targets: &WriteTargets| &targets.0)
    }

    #[inline]
    fn block(&self) -> Option<&AsyncBlock> {
        self.block.get()
    }

    #[inline]
    fn keyed(&self) -> Option<&KeyAndCapturedInputs> {
        self.keyed.get()
    }

    fn free(&mut self, runtime: Option<Handle>) {
        if let Some(value) = self.body.value().replace(None) {
            drops::drop_value(value, runtime.as_ref());
        }
        let (equals, code): (Option<Equals<Body::Value>>, BodySlot<Body::Value>) = self.body.take_all();
        // Key, kept inputs and a closure comparator may carry user drop glue, which teardown never runs inline.
        if let Some(equals) = equals {
            equals.release(runtime.as_ref());
        }
        if let Some(keyed) = self.keyed.get_mut() {
            if let Some(key) = keyed.key.take() {
                drops::drop_later(key, runtime.as_ref());
            }
            if let Some(captured) = keyed.captured.get_mut().take() {
                captured.release(runtime.as_ref());
            }
        }
        // The body last, which most nodes that need their runtime defer: it hands the handle on to its parcel. A
        // run holds a clone of it only during a poll, which holds the node too, so here it is the body's last
        // reference.
        match code {
            Some(code) => drops::drop_later_taking(code, runtime),
            None => drop(runtime),
        }
    }
}

/// What a new record's parts are made of; a part the record lacks is dropped unmade (spec §5).
pub(crate) struct PartsMadeOf<K: NodeValue> {
    pub(crate) value: K,
    pub(crate) body: BodySlot<K>,
    pub(crate) equals: Option<Equals<K>>,
    pub(crate) inputs: InputEdges,
    /// A host-node's outputs' cells, for a record with the part.
    pub(crate) outputs: OutputCells,
    pub(crate) write_targets: Box<[WeakNodeRef]>,
    /// The lease of an async source block's `move` captures.
    pub(crate) lease: Option<SharedLease>,
    /// A keyed node's key, for a record with the part.
    pub(crate) keyed: Option<KeyAndCapturedInputs>,
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
    Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    /// The record made of `init` and `made`, behind its handle's pointer (spec §4.5, §5).
    #[inline]
    pub(crate) fn assemble(init: HeaderInit, made: PartsMadeOf<Body::Value>) -> TypedNodeRef<Body::Value> {
        let PartsMadeOf { value, body, equals, inputs, outputs, write_targets, lease, keyed }: PartsMadeOf<
            Body::Value,
        > = made;
        // A node with a body is seeded once its creation is delivered (spec §11.4 step 7).
        let creation_undelivered: bool = <Body::RunState as OptionalPart<RunSchedule>>::is_present();
        debug_assert!(
            <Body::WriteTargets as OptionalPart<WriteTargets>>::is_present() || write_targets.is_empty(),
            "lithia: write targets for a node without a body"
        );
        debug_assert!(Outputs::is_present() || outputs.is_empty(), "lithia: outputs for a node without the part");
        let parts: HeaderParts<Chroma, Inputs, Outputs, Body, Keyed> = HeaderParts {
            inputs: OptionalPart::made(|| inputs),
            outputs: OptionalPart::made(|| NamedOutputs { own: AtomicBitsCell::new(Stamp::NONE), cells: outputs }),
            keyed: OptionalPart::made(|| match keyed {
                Some(keyed) => keyed,
                None => unreachable!("lithia: a keyed record made without its key"),
            }),
            write_targets: OptionalPart::made(|| WriteTargets(write_targets)),
            block: OptionalPart::made(|| AsyncBlock { lease: Mutex::new(lease) }),
            body: Body::new(value, body, equals),
            scheduling: Mutex::new(SchedulingStateRecord::new(
                creation_undelivered,
                OptionalPart::made(RunSchedule::new),
            )),
        };
        let node: Arc<Self> = Arc::new(HeaderRecord::new(init, parts));
        node
    }
}
