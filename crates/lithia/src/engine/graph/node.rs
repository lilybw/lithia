// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The node record behind every handle, and its scheduler state (spec §5).

use std::any::TypeId;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use crate::engine::sync::{ArcCell, Mutex};
use crate::engine::word::ValueCell;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::options::Equals;
use crate::engine::context::ClosureGuard;
use crate::engine::exec::fast_path::SlowRunHint;
use crate::engine::graph::header::{CreatedInRun, Header, HeaderRecord, KeyedIdentity, phase};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::outputs::{AnyOutput, Emits};
use crate::engine::graph::parts::{
    AsyncBlock, CodePart, KindTail, OptionalPart, ParentEdges, PartAbsent, RuntimeHandle, WriteTargets,
};
use crate::engine::graph::sched::RunSchedule;
use crate::engine::run::yielder::Yielder;
use crate::{NodeValue, Ref};

/// Strong, type-erased reference to a node.
pub(crate) type NodeRef = Arc<dyn AnyNode>;
/// Weak, type-erased reference to a node.
pub(crate) type WeakNodeRef = Weak<dyn AnyNode>;
/// Strong reference to a node of a known value type, whatever its kind.
pub(crate) type TypedNodeRef<K> = Arc<dyn TypedNode<K>>;
/// Weak reference to a node of a known value type, whatever its kind.
pub(crate) type WeakTypedNodeRef<K> = Weak<dyn TypedNode<K>>;
/// A node's parents, in parameter order.
pub(crate) type Parents = Vec<NodeRef>;
/// A node's subscribers, as one release or framing walk reaches them; inline while few.
pub(crate) type Children = smallvec::SmallVec<[NodeRef; 2]>;
/// Counts a node's published changes; its change streams watch the count.
pub(crate) type ChangeSeq = u64;
/// Wakes a node's change streams.
pub(crate) type ChangeSender = watch::Sender<ChangeSeq>;

/// Boxed future of one run.
pub(crate) type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
/// A synchronous body: produces one item per run.
pub(crate) type SyncFn<K> = Arc<dyn Fn() -> K + Send + Sync>;
/// An async body: makes one future per run.
pub(crate) type AsyncFn<K> = Arc<dyn Fn() -> BoxFut<K> + Send + Sync>;
/// A generator body: makes one future per run, which yields items through its yielder.
pub(crate) type GenFn<K> = Arc<dyn Fn(Yielder<K>) -> BoxFut<()> + Send + Sync>;
/// An async source block that yields, made once.
pub(crate) type OnceGenFn<K> = Box<dyn FnOnce(Yielder<K>) -> BoxFut<()> + Send>;
/// A node's body, empty for source nodes and once taken on disposal.
pub(crate) type BodySlot<K> = Option<Body<K>>;

/// The code a node runs.
pub(crate) enum Body<K: NodeValue> {
    /// A synchronous body producing one item.
    Sync(SyncFn<K>),
    /// An async body producing one item.
    Async(AsyncFn<K>),
    /// A generator body producing items through its yielder.
    Gen(GenFn<K>),
    /// An async source block, run once.
    Once(BoxFut<K>),
    /// An async source block that yields, run once.
    OnceGen(OnceGenFn<K>),
}

/// What a node runs and compares with, behind one lock that a run start takes once (spec §11.4 step 1).
pub(crate) struct BodyAndComparator<K: NodeValue> {
    /// Taken on disposal; a reclaiming creation replaces it.
    pub(crate) body: BodySlot<K>,
    /// Empty without `equals`; a reclaiming creation replaces it (spec §10.1, Keyed nodes).
    pub(crate) equals: Option<Equals<K>>,
}

/// What a node keeps of its value type: its value and its code, `C`.
pub(crate) struct Typed<K: NodeValue, C> {
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    pub(crate) value: ValueCell<K>,
    /// Its comparator, and its body if it has one; a run takes copies of both as it starts.
    pub(crate) code: C,
}

/// What a node with a body keeps of its value type; its runs reach it through `AnyNode::typed_any`.
pub(crate) type RunnableTyped<K> = Typed<K, Mutex<BodyAndComparator<K>>>;

/// Internal record of any node whatsoever: its value type, `K`, and one parameter per part, each `PartPresent` or
/// `PartAbsent`; type-erased behind every handle. Its `Drop`, which frees it, is `lifetime::teardown`'s (spec §5).
pub(crate) struct Node<
    K: NodeValue,
    Code: CodePart<K>,
    Parents: OptionalPart<ParentEdges> + Sync = PartAbsent,
    Run: OptionalPart<RunSchedule> = PartAbsent,
    FastPathHint: OptionalPart<SlowRunHint> + Sync = PartAbsent,
    Writes: OptionalPart<WriteTargets> + Sync = PartAbsent,
    Block: OptionalPart<AsyncBlock> + Sync = PartAbsent,
    Keyed: OptionalPart<KeyedIdentity> + Sync = PartAbsent,
    InRun: OptionalPart<CreatedInRun> + Sync = PartAbsent,
    Runtime: OptionalPart<RuntimeHandle> + Sync = PartAbsent,
> {
    pub(crate) typed: Typed<K, Code>,
    /// The state every kind shares, ending in the parts of its own kind (spec §5).
    #[allow(clippy::type_complexity)] // one parameter per part, as the record's own are
    pub(crate) header: HeaderRecord<KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed, InRun, Runtime>>,
}

/// Operations the scheduler needs on a node of any value type and kind.
pub(crate) trait AnyNode: Send + Sync + 'static {
    fn header(&self) -> &Header;
    /// Spawns a run task on the node's runtime.
    fn spawn_run(self: Arc<Self>);
    /// Polls the node's next run once here, borrowing `node`, this node, and taking over `weak` and the
    /// control `kept`, where it leaves its own; the run, boxed, if it did not finish (spec §10.1, §11.4 step 4).
    fn run_here(
        &self,
        node: &NodeRef,
        weak: WeakNodeRef,
        cx: &mut std::task::Context<'_>,
        kept: &mut Option<Arc<crate::engine::run::control::RunControl>>,
    ) -> Option<crate::engine::exec::fast_path::RunTask>;
    /// What it keeps of its value type, as `Any`: a node with a body's is a `RunnableTyped`.
    fn typed_any(&self) -> &(dyn std::any::Any + Send + Sync);
    /// Drops the value where the `disposed` option says so, and the body.
    fn release_payload(&self);
    /// Puts the node, typed, into `slot` if `slot` is an `Option<TypedNodeRef<K>>` of its value type `K`; a keyed
    /// creation's reclaim recovers the value type so, whatever the node's parts.
    fn into_typed_slot(self: Arc<Self>, slot: &mut dyn std::any::Any);
}

/// A node of value type `K`, of any kind: what a handle holds.
pub(crate) trait TypedNode<K: NodeValue>: AnyNode {
    fn value(&self) -> &ValueCell<K>;
    /// Its comparator, and its body if it has one.
    fn code(&self) -> &dyn CodePart<K>;
}

crate::engine::graph::parts::impl_for_every_record!(impl TypedNode<K> {
    #[inline]
    fn value(&self) -> &ValueCell<K> {
        &self.typed.value
    }

    #[inline]
    fn code(&self) -> &dyn CodePart<K> {
        &self.typed.code
    }
});

impl<K: NodeValue> dyn TypedNode<K> {
    /// The current comparator, if the node has one.
    pub(crate) fn comparator(&self) -> Option<Equals<K>> {
        self.code().comparator()
    }

    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    pub(crate) fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        self.code().adopt_equals(equals)
    }
}

crate::engine::graph::parts::impl_for_every_record!(impl AnyNode {
    #[inline]
    fn header(&self) -> &Header {
        &self.header
    }

    fn into_typed_slot(self: Arc<Self>, slot: &mut dyn std::any::Any) {
        if let Some(slot) = slot.downcast_mut::<Option<TypedNodeRef<K>>>() {
            *slot = Some(self);
        }
    }

    #[inline]
    fn typed_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        &self.typed
    }

    fn spawn_run(self: Arc<Self>) {
        let runtime: Option<Handle> = self.header().runtime().cloned();
        let weak: Weak<Self> = Arc::downgrade(&self);
        let weak: WeakNodeRef = weak;
        let future: crate::engine::run::future::RunFuture<K> =
            crate::engine::run::future::RunFuture::new(weak, &self.header, None);
        drop(self);
        crate::engine::exec::spawn::spawn(runtime.as_ref(), future, crate::engine::exec::spawn::RuntimeOrphan::Drop);
    }

    fn run_here(
        &self,
        node: &NodeRef,
        weak: WeakNodeRef,
        cx: &mut std::task::Context<'_>,
        kept: &mut Option<Arc<crate::engine::run::control::RunControl>>,
    ) -> Option<crate::engine::exec::fast_path::RunTask> {
        // A synchronous body runs as a plain call; only other bodies are polled as futures (spec §11.4, step 4).
        if self.header().sync_body() {
            return crate::engine::run::future::run_plain::<K>(node, weak, cx, kept);
        }
        let mut future: crate::engine::run::future::RunFuture<K> =
            crate::engine::run::future::RunFuture::new(weak, &self.header, kept.take());
        // `RunFuture` is `Unpin`, so it may move into a box after this poll.
        match future.poll_with(cx, Some(node)) {
            std::task::Poll::Ready(()) => {
                *kept = future.ended_control();
                None
            }
            std::task::Poll::Pending => Some(Box::pin(future)),
        }
    }

    fn release_payload(&self) {
        let header: &Header = &self.header;
        if header.shape.ghost_fails()
            && let Some(value) = self.typed.value.replace(None)
        {
            crate::engine::lifetime::drops::drop_value(value, header.runtime());
        }
        let body: BodySlot<K> =
            self.typed.code.with_body().and_then(|code: &Mutex<BodyAndComparator<K>>| code.lock().body.take());
        if let Some(body) = body {
            crate::engine::lifetime::drops::drop_later(body, header.runtime());
        }
        for output in header.outputs() {
            output.release(header.shape.ghost_fails(), header.runtime());
        }
    }
});

/// Whose value a commit lands: a source write, which is a run of its own, or an item of a run.
pub(crate) enum CommitOrigin<'a> {
    Write,
    Item(&'a crate::engine::run::control::RunControl),
}

/// Values a commit displaced, dropped once the write lock is released.
pub(crate) struct Displaced<K> {
    /// A value `equals` or a superseded run discarded, or the old value a commit replaced in place.
    pub(crate) discarded: Option<K>,
    pub(crate) previous: Option<Arc<K>>,
}

impl<K> Default for Displaced<K> {
    fn default() -> Displaced<K> {
        Displaced { discarded: None, previous: None }
    }
}

impl<K: NodeValue> Displaced<K> {
    /// Drops what the commit displaced off the protocol (spec §10.3).
    pub(crate) fn release(self, runtime: Option<&Handle>) {
        if let Some(value) = self.discarded {
            crate::engine::lifetime::drops::drop_owned(value, runtime);
        }
        if let Some(old) = self.previous {
            crate::engine::lifetime::drops::drop_value(old, runtime);
        }
    }
}

/// Largest value replaced inside its `Arc`: two moves of 1 KiB under the cell's lock cost about what a new
/// `Arc` costs outside it, and cover a store of 62 `u64` fields (spec §6.1, §11.4 step 1).
const IN_PLACE_LIMIT: usize = 1024;

/// Takes a change's stamp and makes it the version of the node and of its `changed` sub-nodes; called
/// with the value cell's lock held, so no reader sees the new value before its stamp exists (spec §11.4 step 5).
#[inline]
pub(crate) fn stamp_version(header: &Header, changed: SubNodeSet) -> Stamp {
    let stamp: Stamp = crate::engine::graph::ids::stamp();
    debug_assert!(stamp > header.version.load(Ordering::Relaxed), "lithia: a node's version went back");
    // A sub-node's change stamp lands before the node's, which releases read after it (spec §7.6).
    header.stamps.set(changed.intersection(header.stamps.all()), stamp);
    // Readers load it with at least acquire ordering.
    header.version.store(stamp, Ordering::Release);
    stamp
}

/// `stamp_version` for a change of an output, `sub_node`: its `first`, which ends the output's own `Pending`, moves the
/// host-node's state stamp too, which a reader of the output's state reads (spec §3.7 rule 5, §7.6).
#[inline]
pub(crate) fn stamp_output(header: &Header, sub_node: SubNodeSet, first: bool) -> Stamp {
    let stamp: Stamp = stamp_version(header, sub_node);
    if first {
        header.stamps.set(crate::access::sub_nodes::SubNode::STATE.into(), stamp);
    }
    stamp
}

/// Lands `next` over `cell`'s value, `held` if the caller loaded it, under `header`'s node's write lock, unless
/// `equals`, the comparator, finds them equal; returns the change's stamp and sub-nodes (spec §6.1, §6.4).
pub(crate) fn commit<K: NodeValue>(
    header: &Header,
    cell: &ValueCell<K>,
    held: Option<Ref<K>>,
    next: K,
    commit: CommitOrigin<'_>,
    equals: Option<&Equals<K>>,
    displaced: &mut Displaced<K>,
) -> Option<(Stamp, SubNodeSet)> {
    // Compared on a clone, as the value cell's lock is held only for a clone, or a swap and its
    // stamp (spec §11.4 step 1); the clone goes before the value is replaced, which may then reuse its `Arc`.
    // A node with sub-nodes learns which changed, and a value is equal when none did (spec §7.6).
    let (equal, shared, changed): (bool, bool, SubNodeSet) = match equals {
        Some(equals) => match held.or_else(|| cell.load()) {
            Some(current) => {
                let _guard: ClosureGuard = ClosureGuard::enter();
                let changed: SubNodeSet = equals.changed(&current, &next);
                // Held by the cell and this clone, unless a reader shares it.
                (changed.is_empty(), Ref::shared(&current), changed)
            }
            None => (false, true, SubNodeSet::ALL),
        },
        None => {
            drop(held);
            (false, false, SubNodeSet::ALL)
        }
    };
    // An item is a success, equal or not: it ends `Pending` and clears the error (spec §3.4).
    if let CommitOrigin::Item(_) = commit {
        header.succeed(phase::PENDING);
    }
    if equal {
        displaced.discarded = Some(next);
        return None;
    }
    // A host-node's own value has a change stamp of its own, its outputs the others (spec §7.6).
    let host: bool = !header.outputs().is_empty();
    let changed: SubNodeSet = if host { crate::engine::graph::outputs::own_value() } else { changed };
    if let CommitOrigin::Write = commit {
        if !host {
            // A write is a run whose only item is the new value: a success, which clears the error.
            header.runs.advance(Ordering::SeqCst);
            header.succeed(phase::PENDING | phase::FAILED);
        } else {
            // A host-node's body carries its behaviour, so a write neither stops it nor clears its
            // failure; it ends a pending host-node's `Pending`, an error with it (spec §3.4, §3.7 rule 4).
            header.succeed(phase::PENDING);
        }
    }
    let stamp: Stamp = replace(cell, next, shared, displaced, || stamp_version(header, changed));
    if let CommitOrigin::Item(run) = commit {
        run.note_stamp(stamp);
    }
    header.notify_changes();
    // Its values alone: only an output's first change moves a state stamp.
    Some((stamp, changed.intersection(SubNodeSet::VALUES)))
}

/// Stores `next` as the value, in place when no reader holds the current `Arc` and the old value
/// drops inline (spec §10.3), and calls `stamp` before the cell's lock is released (§11.4 step 5).
// Inlined into `commit`, its one caller, so the stamp's closure costs no call.
#[inline(always)]
fn replace<K: NodeValue>(
    value: &ValueCell<K>,
    next: K,
    shared: bool,
    displaced: &mut Displaced<K>,
    stamp: impl Fn() -> Stamp,
) -> Stamp {
    let cell: &ArcCell<K> = match value {
        ValueCell::Shared(cell) => cell,
        // No reader holds a word: it is stored in place, and readers wait for its stamp (spec §11.4 step 5).
        ValueCell::Word(cell) => return cell.store_then(Some(crate::engine::word::to_bits(&next)), &stamp),
    };
    // A value without drop glue is overwritten: one move, and nothing of the old one to drop.
    let next: K = if !shared && std::mem::size_of::<K>() <= IN_PLACE_LIMIT && !std::mem::needs_drop::<K>() {
        match cell.overwrite_unique_then(next, &stamp) {
            Ok(taken) => return taken,
            Err(next) => next,
        }
    } else {
        next
    };
    let next: K =
        if !shared && std::mem::size_of::<K>() <= IN_PLACE_LIMIT && crate::engine::lifetime::drops::drops_inline::<K>()
        {
            match cell.replace_unique_then(next, &stamp) {
                Ok((old, taken)) => {
                    displaced.discarded = Some(old);
                    return taken;
                }
                Err(next) => next,
            }
        } else {
            next
        };
    // Allocated before the lock is taken; the old value drops after it is released.
    let (previous, taken): (Option<Arc<K>>, Stamp) = cell.swap_then(Some(Arc::new(next)), &stamp);
    displaced.previous = previous;
    taken
}

/// Lands a host-node's item, the outputs it emits and then its own value unless `equals` finds it unchanged; the
/// newest stamp, or none if nothing changed (spec §3.7 rule 2, §7.6).
#[allow(clippy::too_many_arguments)]
pub(crate) fn land_item<K: NodeValue>(
    header: &Header,
    cell: &ValueCell<K>,
    own: Option<K>,
    emits: Emits,
    commit: CommitOrigin<'_>,
    equals: Option<&Equals<K>>,
    displaced: &mut Displaced<K>,
    left: &mut crate::engine::graph::outputs::DisplacedOutputs,
) -> Option<Stamp> {
    let outputs: &[Arc<dyn AnyOutput>] = header.outputs();
    let mut changed: SubNodeSet = SubNodeSet::EMPTY;
    let mut newest: Stamp = Stamp::NONE;
    let mut touched: smallvec::SmallVec<[u32; 4]> = smallvec::SmallVec::new();
    let mut shown: bool = false;
    for emit in emits {
        let Some(cell) = outputs.get(emit.index as usize) else {
            continue;
        };
        // Each output's value is stamped under its cell's lock, as a node's own is, so no reader sees
        // it before its stamp exists (spec §11.4 step 5). Every land holds the write lock, as this one does.
        let sub_node: SubNodeSet = crate::engine::graph::outputs::sub_node_of(emit.index);
        let first: bool = !cell.is_emitted();
        if let Some(stamp) = cell.land_any(emit.value, left, &|| stamp_output(header, sub_node, first)) {
            changed = changed.union(sub_node);
            newest = stamp;
            touched.push(emit.index);
            shown |= first;
        }
    }
    if let CommitOrigin::Item(_) = commit {
        header.succeed(phase::PENDING);
    }
    let stamp: Stamp = match own {
        Some(next) => {
            let (equal, shared): (bool, bool) = match equals {
                Some(equals) => match cell.load() {
                    Some(current) => {
                        let _guard: ClosureGuard = ClosureGuard::enter();
                        let equal: bool = equals.changed(&current, &next).is_empty();
                        (equal, Ref::shared(&current))
                    }
                    None => (false, true),
                },
                None => (false, false),
            };
            if equal {
                displaced.discarded = Some(next);
                if changed.is_empty() {
                    return None;
                }
                newest
            } else {
                let own: SubNodeSet = crate::engine::graph::outputs::own_value();
                let stamp: Stamp = replace(cell, next, shared, displaced, || stamp_version(header, own));
                header.notify_changes();
                stamp
            }
        }
        None if changed.is_empty() => return None,
        None => newest,
    };
    if let CommitOrigin::Item(run) = commit {
        run.note_stamp(stamp);
    }
    for index in touched {
        outputs[index as usize].notify();
    }
    if shown {
        header.stamps.wake();
    }
    Some(stamp)
}

/// Whether `K` is `()`: a node of it is an effect.
pub(crate) fn is_unit<K: NodeValue>() -> bool {
    TypeId::of::<K>() == TypeId::of::<()>()
}

#[cfg(all(test, target_pointer_width = "64", not(lithia_loom)))]
mod tests {
    use crate::engine::exec::fast_path::SlowRunHint;
    use crate::engine::graph::header::{CreatedInRun, KeyedIdentity};
    use crate::engine::graph::parts::{
        AsyncDerivedRecord, AsyncSourceRecord, PartAbsent, PartPresent, PlainSourceRecord, RuntimeHandle,
        SyncDerivedRecord, WriteTargets,
    };
    use std::mem::size_of;

    /// What a record of type `R` asks the allocator for: the record and its `Arc`'s two counts.
    fn allocation<R>() -> usize {
        size_of::<R>() + 2 * size_of::<usize>()
    }

    /// The allocations of `$alias<u64, A, B, C>` for each of A, B and C absent or present as `$a`, `$b`, `$c`.
    macro_rules! every_variant {
        ($alias:ident, $a:ty, $b:ty, $c:ty) => {
            [
                (stringify!($alias), allocation::<$alias<u64, PartAbsent, PartAbsent, PartAbsent>>()),
                (stringify!($alias), allocation::<$alias<u64, PartAbsent, PartAbsent, $c>>()),
                (stringify!($alias), allocation::<$alias<u64, PartAbsent, $b, PartAbsent>>()),
                (stringify!($alias), allocation::<$alias<u64, PartAbsent, $b, $c>>()),
                (stringify!($alias), allocation::<$alias<u64, $a, PartAbsent, PartAbsent>>()),
                (stringify!($alias), allocation::<$alias<u64, $a, PartAbsent, $c>>()),
                (stringify!($alias), allocation::<$alias<u64, $a, $b, PartAbsent>>()),
                (stringify!($alias), allocation::<$alias<u64, $a, $b, $c>>()),
            ]
        };
    }

    /// Every kind of node's record, in every variant a creation picks, is a small request to glibc's allocator, which
    /// keeps requests of 1 032 bytes or less in its per-thread cache: at most 1 040 bytes with the `Arc`'s counts.
    #[test]
    fn every_record_stays_within_the_allocators_cached_requests() {
        type Keyed = PartPresent<KeyedIdentity>;
        type InRun = PartPresent<CreatedInRun>;
        type Writes = PartPresent<WriteTargets>;
        let records: [[(&str, usize); 8]; 4] = [
            every_variant!(PlainSourceRecord, Keyed, InRun, PartPresent<RuntimeHandle>),
            every_variant!(AsyncSourceRecord, Writes, Keyed, InRun),
            every_variant!(SyncDerivedRecord, Writes, Keyed, InRun),
            every_variant!(AsyncDerivedRecord, Writes, Keyed, InRun),
        ];
        for (name, bytes) in records.into_iter().flatten() {
            assert!(bytes <= 1_040, "a {name}'s allocation is {bytes} bytes, above the 1 040 allowed");
        }
    }

    /// Prints each kind's record and its parts, for the layout stage's supporting figures:
    /// `cargo test -p lithia-core --lib record_sizes -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints sizes; asserts nothing"]
    fn record_sizes() {
        use crate::engine::graph::header::Sustainers;
        use crate::engine::graph::parts::{AsyncBlock, ParentEdges};
        use crate::engine::graph::sched::{CreatorState, RunSchedule, SchedRecord};
        let arc: usize = 2 * size_of::<usize>();
        println!("PlainSourceRecord<u64> {} (+{arc})", size_of::<PlainSourceRecord<u64>>());
        println!("AsyncSourceRecord<u64> {} (+{arc})", size_of::<AsyncSourceRecord<u64>>());
        println!("SyncDerivedRecord<u64> {} (+{arc})", size_of::<SyncDerivedRecord<u64>>());
        println!("AsyncDerivedRecord<u64> {} (+{arc})", size_of::<AsyncDerivedRecord<u64>>());
        println!("SchedRecord<PartAbsent> {}", size_of::<SchedRecord<PartAbsent>>());
        println!("SchedRecord<PartPresent<RunSchedule>> {}", size_of::<SchedRecord<PartPresent<RunSchedule>>>());
        println!("RunSchedule {}", size_of::<RunSchedule>());
        println!("ParentEdges {}", size_of::<ParentEdges>());
        println!("SlowRunHint {}", size_of::<SlowRunHint>());
        println!("WriteTargets {}", size_of::<WriteTargets>());
        println!("RuntimeHandle {}", size_of::<RuntimeHandle>());
        println!("AsyncBlock {}", size_of::<AsyncBlock>());
        println!("Sustainers {}", size_of::<Sustainers>());
        println!("CreatedInRun {}", size_of::<CreatedInRun>());
        println!("KeyedIdentity {}", size_of::<KeyedIdentity>());
        println!("CreatorState {}", size_of::<CreatorState>());
        println!(
            "Typed<u64, ComparatorOnly> {}",
            size_of::<super::Typed<u64, crate::engine::graph::parts::ComparatorOnly<u64>>>()
        );
        println!("RunnableTyped<u64> {}", size_of::<super::RunnableTyped<u64>>());
        println!("Place<u64> {}", size_of::<crate::engine::graph::place::Place<u64>>());
        println!("SourceNode<u64> {}", size_of::<crate::api::handle::SourceNode<u64>>());
    }

    /// A node's value lives outside its record, so every value type's record of one kind is the same size.
    #[test]
    fn a_node_record_is_the_same_size_for_every_value_type() {
        assert_eq!(size_of::<PlainSourceRecord<u64>>(), size_of::<PlainSourceRecord<[u8; 4096]>>());
        assert_eq!(size_of::<AsyncSourceRecord<u64>>(), size_of::<AsyncSourceRecord<[u8; 4096]>>());
        assert_eq!(size_of::<SyncDerivedRecord<u64>>(), size_of::<SyncDerivedRecord<[u8; 4096]>>());
        assert_eq!(size_of::<AsyncDerivedRecord<u64>>(), size_of::<AsyncDerivedRecord<[u8; 4096]>>());
    }
}
