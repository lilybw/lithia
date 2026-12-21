// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The parts a node's record is composed of: each kind of node names the parts it has, chosen at compile time by the
//! creation function of its `node!` form, and a part it lacks takes no bytes (spec §5).

use crate::NodeValue;
use crate::api::options::Equals;
use crate::engine::exec::fast_path::SlowRunHint;
use crate::engine::graph::header::{ChainRoot, Kind};
use crate::engine::graph::ids::{Atomic, NodeId, RunId};
use crate::engine::graph::node::{BodyAndComparator, BodySlot, Parents, WeakNodeRef};
use crate::engine::graph::sched::{RunSchedule, Sched, SchedRecord};
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::sync::{Mutex, MutexGuard};

/// A part a kind of node may have: `PartPresent` holds it, `PartAbsent` takes no bytes.
/// `let parents: Option<&ParentEdges> = tail.parents.get();`
pub(crate) trait OptionalPart<T>: Send + 'static {
    /// The part `make` makes, or nothing for a kind without it.
    fn made(make: impl FnOnce() -> T) -> Self
    where
        Self: Sized;
    fn get(&self) -> Option<&T>;
    fn get_mut(&mut self) -> Option<&mut T>;
}

/// A part a kind of node has.
pub(crate) struct PartPresent<T>(pub(crate) T);

/// A part a kind of node lacks: zero bytes.
pub(crate) struct PartAbsent;

impl<T: Send + 'static> OptionalPart<T> for PartPresent<T> {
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

/// The parts a kind of node is composed of; the creation function of each `node!` form names its kind (spec §4.5).
/// `fn new_node<K: NodeValue, P: PartsOfKind>(…) -> TypedNodeRef<K>`
pub(crate) trait PartsOfKind: Send + Sync + 'static {
    /// What created the node.
    const KIND: Kind;
    /// Its code: a body and its comparator, or a plain source's comparator alone.
    type Code<K: NodeValue>: CodePart<K>;
    /// Its edges to its parents.
    type Parents: OptionalPart<ParentEdges> + Sync;
    /// What its body keeps between runs.
    type Body: OptionalPart<BodyState> + Sync;
    /// An async source block's run id and lease.
    type Block: OptionalPart<AsyncBlock> + Sync;
    /// Its run state, under its scheduling lock.
    type Run: OptionalPart<RunSchedule>;
}

/// `node!(value)` and a source host-node: a value written from outside and compared, never run, framed or
/// seeded (spec §3.1, §3.7).
pub(crate) struct PlainSourceParts;

/// `node!(async { … })`: a source fed by one async block, which runs (spec §8).
pub(crate) struct AsyncSourceParts;

/// `node!(|deps| …)`: a body run on its parents (spec §3.1).
pub(crate) struct DerivedParts;

impl PartsOfKind for PlainSourceParts {
    const KIND: Kind = Kind::Source;
    type Code<K: NodeValue> = ComparatorOnly<K>;
    type Parents = PartAbsent;
    type Body = PartAbsent;
    type Block = PartAbsent;
    type Run = PartAbsent;
}

impl PartsOfKind for AsyncSourceParts {
    const KIND: Kind = Kind::AsyncSource;
    type Code<K: NodeValue> = Mutex<BodyAndComparator<K>>;
    type Parents = PartAbsent;
    type Body = PartPresent<BodyState>;
    type Block = PartPresent<AsyncBlock>;
    type Run = PartPresent<RunSchedule>;
}

impl PartsOfKind for DerivedParts {
    const KIND: Kind = Kind::Derived;
    type Code<K: NodeValue> = Mutex<BodyAndComparator<K>>;
    type Parents = PartPresent<ParentEdges>;
    type Body = PartPresent<BodyState>;
    type Block = PartAbsent;
    type Run = PartPresent<RunSchedule>;
}

/// A source whose body may write other nodes, which no `node!` form makes: for the tests of support's counts.
#[cfg(test)]
pub(crate) struct WritingSourceParts;

#[cfg(test)]
impl PartsOfKind for WritingSourceParts {
    const KIND: Kind = Kind::Source;
    type Code<K: NodeValue> = ComparatorOnly<K>;
    type Parents = PartAbsent;
    type Body = PartPresent<BodyState>;
    type Block = PartAbsent;
    type Run = PartAbsent;
}

/// A node's edges to its parents (spec §5, §7.2).
pub(crate) struct ParentEdges {
    /// Strong references to the parents; taken on disposal.
    pub(crate) parents: Mutex<Option<Parents>>,
    /// Parent ids, sorted; a parent's index is its position here.
    pub(crate) parent_ids: Box<[NodeId]>,
    /// Where its chain of single parents begins; fixed, as its parents are.
    pub(crate) chain_root: ChainRoot,
}

/// What a node's body keeps between its runs (spec §7.4, §11.4 step 4).
pub(crate) struct BodyState {
    /// Nodes this node's body may write.
    pub(crate) targets: Box<[WeakNodeRef]>,
    /// Whether its body is synchronous, so its runs may take the fast path (spec §11.4, step 4).
    pub(crate) sync_body: bool,
    /// Whether its runs proved heavy on the fast path, so a step spreads them at once (spec §11.4, step 4).
    pub(crate) heavy: SlowRunHint,
}

/// An async source block's run id and lease (spec §4.2, §8).
pub(crate) struct AsyncBlock {
    /// The run id the block may run under; a write or a new block moves the node's `runs` past it.
    pub(crate) block_run: Atomic<RunId>,
    /// The lease of the block's `move` captures, ended once the block stops for good.
    pub(crate) lease: Mutex<Option<SharedLease>>,
}

/// The parts of a kind of node that end its header, its scheduling lock last (spec §5, §11.4 step 1).
pub(crate) struct KindTail<P: PartsOfKind> {
    pub(crate) parents: P::Parents,
    pub(crate) body: P::Body,
    pub(crate) block: P::Block,
    /// The node's scheduling lock, whose state ends in the kind's run part.
    pub(crate) sched: Mutex<SchedRecord<P::Run>>,
}

/// The parts that end a header, of whichever kind: what `Header` reaches them through.
pub(crate) trait HeaderTail: Send + Sync + 'static {
    fn sched(&self) -> &Mutex<Sched>;
    fn sched_mut(&mut self) -> &mut Sched;
    fn parents(&self) -> Option<&ParentEdges>;
    fn body(&self) -> Option<&BodyState>;
    fn block(&self) -> Option<&AsyncBlock>;
}

impl<P: PartsOfKind> HeaderTail for KindTail<P> {
    #[inline]
    fn sched(&self) -> &Mutex<Sched> {
        &self.sched
    }

    #[inline]
    fn sched_mut(&mut self) -> &mut Sched {
        self.sched.get_mut()
    }

    #[inline]
    fn parents(&self) -> Option<&ParentEdges> {
        self.parents.get()
    }

    #[inline]
    fn body(&self) -> Option<&BodyState> {
        self.body.get()
    }

    #[inline]
    fn block(&self) -> Option<&AsyncBlock> {
        self.block.get()
    }
}

/// A node's code: its comparator, and the body a node with one runs (spec §6.4, §10.1).
pub(crate) trait CodePart<K: NodeValue>: Send + Sync + 'static {
    fn new(body: BodySlot<K>, equals: Option<Equals<K>>) -> Self
    where
        Self: Sized;
    /// The current comparator, if the node has one.
    fn comparator(&self) -> Option<Equals<K>>;
    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>>;
    /// Its body and comparator, behind the lock a run start takes once, if it has a body (spec §11.4 step 1).
    fn with_body(&self) -> Option<&Mutex<BodyAndComparator<K>>>;
    /// Its comparator and body, taken as the node is freed.
    fn take_all(&mut self) -> (Option<Equals<K>>, BodySlot<K>);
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

impl<K: NodeValue> CodePart<K> for Mutex<BodyAndComparator<K>> {
    fn new(body: BodySlot<K>, equals: Option<Equals<K>>) -> Self {
        Mutex::new(BodyAndComparator { body, equals })
    }

    fn comparator(&self) -> Option<Equals<K>> {
        self.lock().equals.clone()
    }

    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        let mut code: MutexGuard<'_, BodyAndComparator<K>> = self.lock();
        adopt_into(&mut code.equals, equals)
    }

    #[inline]
    fn with_body(&self) -> Option<&Mutex<BodyAndComparator<K>>> {
        Some(self)
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, BodySlot<K>) {
        let code: &mut BodyAndComparator<K> = self.get_mut();
        (code.equals.take(), code.body.take())
    }
}

/// A plain source's code: its comparator, which a reclaiming creation may replace (spec §10.1, Keyed nodes).
pub(crate) struct ComparatorOnly<K: NodeValue>(Mutex<Option<Equals<K>>>);

impl<K: NodeValue> CodePart<K> for ComparatorOnly<K> {
    fn new(body: BodySlot<K>, equals: Option<Equals<K>>) -> Self {
        debug_assert!(body.is_none(), "lithia: a plain source has no body");
        ComparatorOnly(Mutex::new(equals))
    }

    fn comparator(&self) -> Option<Equals<K>> {
        self.0.lock().clone()
    }

    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        adopt_into(&mut self.0.lock(), equals)
    }

    #[inline]
    fn with_body(&self) -> Option<&Mutex<BodyAndComparator<K>>> {
        None
    }

    fn take_all(&mut self) -> (Option<Equals<K>>, BodySlot<K>) {
        (self.0.get_mut().take(), None)
    }
}
