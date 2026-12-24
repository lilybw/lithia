// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The parts a node's record is composed of: one type parameter of the record per part, present or absent, chosen at
//! compile time by the creation function of its `node!` form; a part it lacks takes no bytes (spec §5).

use std::sync::Arc;

use tokio::runtime::Handle;

use crate::NodeValue;
use crate::api::options::Equals;
use crate::engine::exec::fast_path::SlowRunHint;
use crate::engine::graph::header::{ChainRoot, CreatedInRun, HeaderInit, HeaderRecord, KeyedIdentity, Kind};
use crate::engine::graph::ids::{Atomic, NodeId, RunId};
use crate::engine::graph::node::{
    BodyAndComparator, BodySlot, Node, Parents, Typed, TypedNode, TypedNodeRef, WeakNodeRef,
};
use crate::engine::graph::sched::{RunSchedule, Sched, SchedRecord};
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::engine::word::ValueCell;

/// A part a kind of node may have: `PartPresent` holds it, `PartAbsent` takes no bytes; whether it is present is
/// constant per type. `let parents: Option<&ParentEdges> = tail.parents.get();`
// `pub` where nothing outside the crate can name it: `KeyOption::IdentityPart`, of the macro's surface, names it.
pub trait OptionalPart<T>: Send + 'static {
    /// Whether a record of this type has the part.
    fn is_present() -> bool
    where
        Self: Sized;
    /// The part `make` makes, or nothing for a kind without it.
    fn made(make: impl FnOnce() -> T) -> Self
    where
        Self: Sized;
    /// The part, if the record has it.
    fn get(&self) -> Option<&T>;
    /// The part, if the record has it, to change.
    fn get_mut(&mut self) -> Option<&mut T>;
}

/// A part a kind of node has.
pub struct PartPresent<T>(pub(crate) T);

/// A part a kind of node lacks: zero bytes.
pub struct PartAbsent;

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

/// Writes an `impl` over every record, `Node<K, Code, Parents, Run, FastPathHint, Writes, Block, Keyed, InRun,
/// Runtime>`, with the bounds its parameters have: `impl_for_every_record!(impl AnyNode { … });`
macro_rules! impl_for_every_record {
    ($(#[$attr:meta])* impl $($trait:path)? { $($body:tt)* }) => {
        $(#[$attr])*
        impl<
            K: $crate::NodeValue,
            Code: $crate::engine::graph::parts::CodePart<K>,
            Parents: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::parts::ParentEdges> + Sync,
            Run: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::sched::RunSchedule>,
            FastPathHint: $crate::engine::graph::parts::OptionalPart<
                $crate::engine::exec::fast_path::SlowRunHint,
            > + Sync,
            Writes: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::parts::WriteTargets> + Sync,
            Block: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::parts::AsyncBlock> + Sync,
            Keyed: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::header::KeyedIdentity> + Sync,
            InRun: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::header::CreatedInRun> + Sync,
            Runtime: $crate::engine::graph::parts::OptionalPart<$crate::engine::graph::parts::RuntimeHandle> + Sync,
        > $($trait for)? $crate::engine::graph::node::Node<
            K, Code, Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime,
        > {
            $($body)*
        }
    };
}
pub(crate) use impl_for_every_record;

/// What a body's run needs, of a kind with a body: its comparator and body behind their lock.
pub(crate) type LockedBody<K> = Mutex<BodyAndComparator<K>>;

/// `node!(value)` and a source host-node: written from outside and compared, never run (spec §3.1, §3.7).
/// `type KeyedSource = PlainSourceRecord<u64, PartPresent<KeyedIdentity>>;`
pub(crate) type PlainSourceRecord<K, Keyed = PartAbsent, InRun = PartAbsent, Runtime = PartAbsent> =
    Node<K, ComparatorOnly<K>, PartAbsent, PartAbsent, PartAbsent, PartAbsent, PartAbsent, Keyed, InRun, Runtime>;

/// `node!(async { … })` and an async source host-node: a source fed by one async block, which runs (spec §8).
pub(crate) type AsyncSourceRecord<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> = Node<
    K,
    LockedBody<K>,
    PartAbsent,
    PartPresent<RunSchedule>,
    PartAbsent,
    Writes,
    PartPresent<AsyncBlock>,
    Keyed,
    InRun,
    PartPresent<RuntimeHandle>,
>;

/// `node!(|deps| …)` of a synchronous body, a host-node's too: it may run on the fast path (spec §11.4 step 4).
pub(crate) type SyncDerivedRecord<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> = Node<
    K,
    LockedBody<K>,
    PartPresent<ParentEdges>,
    PartPresent<RunSchedule>,
    PartPresent<SlowRunHint>,
    Writes,
    PartAbsent,
    Keyed,
    InRun,
    PartPresent<RuntimeHandle>,
>;

/// `node!(|deps| …)` of an async or generator body, a host-node's too: each run is a task of its own (spec §8).
pub(crate) type AsyncDerivedRecord<K, Writes = PartAbsent, Keyed = PartAbsent, InRun = PartAbsent> = Node<
    K,
    LockedBody<K>,
    PartPresent<ParentEdges>,
    PartPresent<RunSchedule>,
    PartAbsent,
    Writes,
    PartAbsent,
    Keyed,
    InRun,
    PartPresent<RuntimeHandle>,
>;

/// A source whose body may write other nodes, which no `node!` form makes: for the tests of support's counts.
#[cfg(test)]
pub(crate) type WritingSourceRecord<K, InRun = PartAbsent, Runtime = PartAbsent> = Node<
    K,
    ComparatorOnly<K>,
    PartAbsent,
    PartAbsent,
    PartAbsent,
    PartPresent<WriteTargets>,
    PartAbsent,
    PartAbsent,
    InRun,
    Runtime,
>;

/// A source with a run state, which no `node!` form makes: for the tests of the run protocol, which need no runtime.
#[cfg(test)]
pub(crate) type RunningSourceRecord<
    K,
    Writes = PartAbsent,
    Keyed = PartAbsent,
    InRun = PartAbsent,
    Runtime = PartAbsent,
> = Node<
    K,
    ComparatorOnly<K>,
    PartAbsent,
    PartPresent<RunSchedule>,
    PartAbsent,
    Writes,
    PartAbsent,
    Keyed,
    InRun,
    Runtime,
>;

/// The record of a `node!` form, given the parts its creation decides; a form ignores a part its records always or
/// never have (spec §4.5, §5). `type Made = <SyncDerivedForm as RecordOfForm<u32>>::Record<…>;`
pub(crate) trait RecordOfForm<K: NodeValue>: 'static {
    /// What a node of this form is.
    const KIND: Kind;
    type Record<Writes, Keyed, InRun, Runtime>: AssembledRecord<K>
    where
        Writes: OptionalPart<WriteTargets> + Sync,
        Keyed: OptionalPart<KeyedIdentity> + Sync,
        InRun: OptionalPart<CreatedInRun> + Sync,
        Runtime: OptionalPart<RuntimeHandle> + Sync;
}

/// What a new record's parts are made of; a part the record lacks is dropped unmade (spec §5).
pub(crate) struct PartsMadeOf<K: NodeValue> {
    pub(crate) value: K,
    pub(crate) body: BodySlot<K>,
    pub(crate) equals: Option<Equals<K>>,
    pub(crate) parents: ParentEdges,
    pub(crate) targets: Box<[WeakNodeRef]>,
    /// The lease of an async source block's `move` captures.
    pub(crate) lease: Option<SharedLease>,
    /// A keyed node's identity, for a record with the part.
    pub(crate) keyed: Option<KeyedIdentity>,
    /// What a node created in a run keeps of its creation.
    pub(crate) created: Option<CreatedInRun>,
    pub(crate) runtime: Option<Handle>,
}

/// A record creation makes: any `Node` (spec §4.5, §5).
/// `let node: TypedNodeRef<u32> = SyncDerivedRecord::<u32>::assemble(init, made);`
pub(crate) trait AssembledRecord<K: NodeValue>: TypedNode<K> + Sized {
    /// The record made of `init` and `made`, behind its handle's pointer.
    fn assemble(init: HeaderInit, made: PartsMadeOf<K>) -> TypedNodeRef<K>;
}

impl_for_every_record!(impl AssembledRecord<K> {
    #[inline]
    fn assemble(init: HeaderInit, made: PartsMadeOf<K>) -> TypedNodeRef<K> {
        let PartsMadeOf { value, body, equals, parents, targets, lease, keyed, created, runtime }: PartsMadeOf<K> =
            made;
        debug_assert!(Writes::is_present() || targets.is_empty(), "lithia: write targets for a record without them");
        debug_assert!(InRun::is_present() || created.is_none(), "lithia: a creation part for a record without it");
        debug_assert!(Runtime::is_present() || runtime.is_none(), "lithia: a runtime for a record without one");
        let unseeded: bool = init.kind != Kind::Source;
        let parts: KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime> = KindTail {
            parents: Parents::made(|| parents),
            fast_path_hint: FastPathHint::made(Default::default),
            writes: Writes::made(|| WriteTargets(targets)),
            block: Block::made(|| AsyncBlock { block_run: Atomic::new(RunId::FIRST), lease: Mutex::new(lease) }),
            keyed: Keyed::made(|| match keyed {
                Some(identity) => identity,
                None => unreachable!("lithia: a keyed record made without its key"),
            }),
            in_run: InRun::made(|| match created {
                Some(created) => created,
                None => unreachable!("lithia: a record of a node created in a run made without its creation"),
            }),
            runtime: Runtime::made(|| RuntimeHandle(runtime)),
            sched: Mutex::new(SchedRecord::new(unseeded, Run::made(RunSchedule::new))),
        };
        let node: Arc<Self> = Arc::new(Node {
            typed: Typed { value: ValueCell::new(Some(value)), code: Code::new(body, equals) },
            header: HeaderRecord::new(init, parts),
        });
        node
    }
});

/// The form of `node!(value)` and a source host-node: no body, so no write targets; its runtime only if it needs one.
pub(crate) struct PlainSourceForm;

/// The form of `node!(async { … })` and an async source host-node: a body, which needs its runtime.
pub(crate) struct AsyncSourceForm;

/// The form of a derived node of a synchronous body.
pub(crate) struct SyncDerivedForm;

/// The form of a derived node of an async or generator body.
pub(crate) struct AsyncDerivedForm;

/// The form of the tests' source whose body may write other nodes.
#[cfg(test)]
pub(crate) struct WritingSourceForm;

/// The form of the tests' source with a run state.
#[cfg(test)]
pub(crate) struct RunningSourceForm;

/// Writes `RecordOfForm`'s `impl` for a form, naming the record each choice of the parts a creation decides makes:
/// `record_of_form!(PlainSourceForm, Source, |Writes, Keyed, InRun, Runtime| { PlainSourceRecord<K, …> });`
macro_rules! record_of_form {
    ($form:ty, $kind:ident, |$writes:ident, $keyed:ident, $in_run:ident, $runtime:ident| { $record:ty }) => {
        impl<K: NodeValue> RecordOfForm<K> for $form {
            const KIND: Kind = Kind::$kind;
            type Record<$writes, $keyed, $in_run, $runtime>
                = $record
            where
                $writes: OptionalPart<WriteTargets> + Sync,
                $keyed: OptionalPart<KeyedIdentity> + Sync,
                $in_run: OptionalPart<CreatedInRun> + Sync,
                $runtime: OptionalPart<RuntimeHandle> + Sync;
        }
    };
}

record_of_form!(PlainSourceForm, Source, |Writes, Keyed, InRun, Runtime| {
    PlainSourceRecord<K, Keyed, InRun, Runtime>
});
record_of_form!(AsyncSourceForm, AsyncSource, |Writes, Keyed, InRun, Runtime| {
    AsyncSourceRecord<K, Writes, Keyed, InRun>
});
record_of_form!(SyncDerivedForm, Derived, |Writes, Keyed, InRun, Runtime| {
    SyncDerivedRecord<K, Writes, Keyed, InRun>
});
record_of_form!(AsyncDerivedForm, Derived, |Writes, Keyed, InRun, Runtime| {
    AsyncDerivedRecord<K, Writes, Keyed, InRun>
});
#[cfg(test)]
record_of_form!(WritingSourceForm, Source, |Writes, Keyed, InRun, Runtime| {
    WritingSourceRecord<K, InRun, Runtime>
});
#[cfg(test)]
record_of_form!(RunningSourceForm, Source, |Writes, Keyed, InRun, Runtime| {
    RunningSourceRecord<K, Writes, Keyed, InRun, Runtime>
});

/// A node's edges to its parents (spec §5, §7.2).
pub(crate) struct ParentEdges {
    /// Strong references to the parents; taken on disposal.
    pub(crate) parents: Mutex<Option<Parents>>,
    /// Parent ids, sorted; a parent's index is its position here.
    pub(crate) parent_ids: Box<[NodeId]>,
    /// Where its chain of single parents begins; fixed, as its parents are.
    pub(crate) chain_root: ChainRoot,
}

/// The nodes a node's body may write, of a kind whose body writes (spec §7.4).
pub(crate) struct WriteTargets(pub(crate) Box<[WeakNodeRef]>);

/// The runtime a node's runs and deferred drops go to, taken as it is freed; none under loom, whose models run every
/// task on their own executor. A plain source has it only if it needs it (`expand/create.rs`, `needs_runtime`).
pub(crate) struct RuntimeHandle(pub(crate) Option<Handle>);

/// An async source block's run id and lease (spec §4.2, §8).
pub(crate) struct AsyncBlock {
    /// The run id the block may run under; a write or a new block moves the node's `runs` past it.
    pub(crate) block_run: Atomic<RunId>,
    /// The lease of the block's `move` captures, ended once the block stops for good.
    pub(crate) lease: Mutex<Option<SharedLease>>,
}

/// The parts of a kind of node that end its header, its scheduling lock last (spec §5, §11.4 step 1).
pub(crate) struct KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime> {
    pub(crate) parents: Parents,
    pub(crate) fast_path_hint: FastPathHint,
    pub(crate) writes: Writes,
    pub(crate) block: Block,
    pub(crate) keyed: Keyed,
    pub(crate) in_run: InRun,
    pub(crate) runtime: Runtime,
    /// The node's scheduling lock, whose state ends in the kind's run part.
    pub(crate) sched: Mutex<SchedRecord<Run>>,
}

/// The parts that end a header, of whichever kind: what `Header` reaches them through.
pub(crate) trait HeaderTail: Send + Sync + 'static {
    fn sched(&self) -> &Mutex<Sched>;
    fn sched_mut(&mut self) -> &mut Sched;
    fn parents(&self) -> Option<&ParentEdges>;
    /// The fast path's hint, for a synchronous body.
    fn slow_run_hint(&self) -> Option<&SlowRunHint>;
    /// Whether its body is synchronous: only such a body runs on the fast path, so it alone has the hint (spec §11.4,
    /// step 4).
    fn body_is_sync(&self) -> bool;
    /// The nodes its body may write; none for a kind whose body writes nothing.
    fn write_targets(&self) -> &[WeakNodeRef];
    fn block(&self) -> Option<&AsyncBlock>;
    /// A keyed node's identity (spec §10.1, Keyed nodes).
    fn keyed(&self) -> Option<&KeyedIdentity>;
    /// What a node created in a run keeps of its creation (spec §7.2, §7.4).
    fn created_in_run(&self) -> Option<&CreatedInRun>;
    /// The runtime its runs and deferred drops go to, if it has one.
    fn runtime(&self) -> Option<&Handle>;
}

impl<Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime> HeaderTail
    for KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime>
where
    Parents: OptionalPart<ParentEdges> + Sync,
    Run: OptionalPart<RunSchedule>,
    FastPathHint: OptionalPart<SlowRunHint> + Sync,
    Writes: OptionalPart<WriteTargets> + Sync,
    Block: OptionalPart<AsyncBlock> + Sync,
    Keyed: OptionalPart<KeyedIdentity> + Sync,
    InRun: OptionalPart<CreatedInRun> + Sync,
    Runtime: OptionalPart<RuntimeHandle> + Sync,
{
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
    fn slow_run_hint(&self) -> Option<&SlowRunHint> {
        self.fast_path_hint.get()
    }

    #[inline]
    fn body_is_sync(&self) -> bool {
        FastPathHint::is_present()
    }

    #[inline]
    fn write_targets(&self) -> &[WeakNodeRef] {
        self.writes.get().map_or(&[], |writes: &WriteTargets| &writes.0)
    }

    #[inline]
    fn block(&self) -> Option<&AsyncBlock> {
        self.block.get()
    }

    #[inline]
    fn keyed(&self) -> Option<&KeyedIdentity> {
        self.keyed.get()
    }

    #[inline]
    fn created_in_run(&self) -> Option<&CreatedInRun> {
        self.in_run.get()
    }

    #[inline]
    fn runtime(&self) -> Option<&Handle> {
        self.runtime.get().and_then(|runtime: &RuntimeHandle| runtime.0.as_ref())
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
