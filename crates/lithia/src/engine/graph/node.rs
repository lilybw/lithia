// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The node record behind every handle, and its scheduler state (spec §5).

use std::any::TypeId;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use crate::engine::sync::{ArcCell, Mutex, MutexGuard};
use crate::engine::value_cell::ValueCell;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::access::sub_nodes::SubNode;
use crate::api::options::Equals;
use crate::engine::context::ClosureGuard;
use crate::engine::exec::fast_path::BackToBackRuns;
use crate::engine::graph::header::{Header, HeaderRecord, phase};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::outputs::{
    AnyOutput, AnyValue, DisplacedOutputs, Emit, Emits, EmitsThatDiffer, land_together,
};
use crate::engine::graph::parts::{BodyPart, ChromaPart, HeaderParts, HeaderTail, InputsPart, KeyedPart, OutputsPart};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::run::control::RunControl;
use crate::{NodeValue, Ref};

/// Strong, type-erased reference to a node: its header's fields are read in place, its parts through their vtable.
pub(crate) type NodeRef = Arc<Header>;
/// Weak, type-erased reference to a node.
pub(crate) type WeakNodeRef = Weak<Header>;
/// Strong reference to a node of a known value type, whatever its parts.
pub(crate) type TypedNodeRef<K> = Arc<HeaderRecord<dyn TypedNode<K>>>;
/// Weak reference to a node of a known value type, whatever its parts.
pub(crate) type WeakTypedNodeRef<K> = Weak<HeaderRecord<dyn TypedNode<K>>>;
/// A node's parents, once each, in id order.
pub(crate) type Parents = Vec<NodeRef>;
/// A node's children, once each; inline while few.
pub(crate) type Children = smallvec::SmallVec<[NodeRef; 2]>;
/// The edges to a node's sub-nodes that one release or framing walk reaches, each a child and the sub-node it reads;
/// inline while few (spec §7.6).
pub(crate) type Readers = smallvec::SmallVec<[(NodeRef, SubNode); 2]>;
/// Counts a node's published changes; its change streams watch the count.
pub(crate) type ChangeSeq = u64;
/// Wakes a node's change streams.
pub(crate) type ChangeSender = watch::Sender<ChangeSeq>;

/// Wakes the streams of the sender in `slot`, if one was made, once the slot's lock is released: a waker may run a
/// task that takes it again, to make a stream or to write (spec §11.4 step 1).
pub(crate) fn wake_streams(slot: &Mutex<Option<ChangeSender>>) {
    // Cloned, the sender wakes the same streams, also if disposal takes the slot's own meanwhile.
    let sender: Option<ChangeSender> = slot.lock().clone();
    if let Some(sender) = sender {
        sender.send_modify(|seq: &mut ChangeSeq| *seq = seq.wrapping_add(1));
    }
}

/// Boxed future of one run.
pub(crate) type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
/// A synchronous body: a run is one call, which returns the run's last item, or none.
pub(crate) type SyncFn<K> = Arc<dyn Fn() -> Option<K> + Send + Sync>;
/// An async body: makes one future per run, which gives the run's last item, or none.
pub(crate) type AsyncFn<K> = Arc<dyn Fn() -> BoxFut<Option<K>> + Send + Sync>;
/// A node's code, once taken on disposal.
pub(crate) type BodySlot<K> = Option<BodyCode<K>>;

/// The code a node's body runs. The value it returns is its run's last item; one that emits its node's own value
/// itself, as `emits_node` says, may return none (spec §3.6).
pub(crate) enum BodyCode<K: NodeValue> {
    /// A synchronous body.
    Sync { call: SyncFn<K>, emits_node: bool },
    /// An async body.
    Async { future: AsyncFn<K>, emits_node: bool },
    /// An async source block that has not started; the run that starts it takes it (spec §8).
    Once { block: BoxFut<Option<K>>, emits_node: bool },
}

/// What a node runs and compares with, behind one lock that a run start takes once (spec §11.4 step 1).
pub(crate) struct BodyAndComparator<K: NodeValue> {
    /// Taken on disposal, and an async source block by its run or a write; a reclaiming creation replaces it.
    pub(crate) body: BodySlot<K>,
    /// Empty without `equals`; a reclaiming creation replaces it (spec §10.1, Keyed nodes).
    pub(crate) equals: Option<Equals<K>>,
}

/// The record of any node: its header, which ends in one parameter per part of `node!`'s syntax, its value type the
/// body's; type-erased behind every handle. Its `Drop`, which frees it, is `lifetime::teardown`'s (spec §4.5, §5).
pub(crate) type Node<Chroma, Inputs, Outputs, Body, Keyed> =
    HeaderRecord<HeaderParts<Chroma, Inputs, Outputs, Body, Keyed>>;

/// The parts of a node of any value type, and the operations the scheduler needs on them; one that needs the rest of
/// the node is given its header.
pub(crate) trait AnyNode: HeaderTail + std::any::Any {
    /// Whether its value type is `()`: it is an effect.
    fn is_effect(&self) -> bool;
    /// The function that spawns a run task of a node with these parts on the node's runtime.
    fn run_spawner(&self) -> fn(NodeRef);
    /// Runs the next run of a node whose body is synchronous here, as a plain call: borrows `node`, this node, takes
    /// over `weak`, and uses what the run before `passed_on`, leaving its own (spec §10.1, §11.4 step 4).
    fn run_here(&self, node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns);
    /// Whether it holds an async source block that has not started, and that no write has overtaken (spec §8).
    fn has_unstarted_block(&self) -> bool;
    /// Calls `land` while its code and run id cannot be swapped: under its code's lock, where it has a body (spec §8).
    fn while_code_is_held(&self, land: &mut dyn FnMut());
    /// Its body, as `Any`: a node with a body's is a `BodyAndValue<K>`, which its runs reach.
    fn typed_any(&self) -> &(dyn std::any::Any + Send + Sync);
    /// Compares `next`, emitted as its own value, with the current one by `equals`, its run's comparator (spec §6.4).
    fn compare_own(&self, header: &Header, next: &AnyValue, equals: &RunComparator) -> Comparison;
    /// Lands `next`, compared so, as an item of `run`, under the write lock; whether it changed the value, and what
    /// it displaced, to drop after the lock.
    fn land_own(
        &self,
        header: &Header,
        next: AnyValue,
        comparison: Comparison,
        run: &RunControl,
    ) -> (bool, DisplacedOwn);
    /// Drops the value where the `disposed` option says so, and the code.
    fn release_payload(&self, header: &Header);
    /// Puts `node`, this node, typed, into `slot` if `slot` is an `Option<TypedNodeRef<K>>` of its value type `K`; a
    /// keyed creation's reclaim recovers the value type so, whatever the node's parts.
    fn fill_typed_slot(&self, node: &NodeRef, slot: &mut dyn std::any::Any);
}

/// The parts of a node of value type `K`, whichever they are: what a handle's reference ends in.
pub(crate) trait TypedNode<K: NodeValue>: AnyNode {
    fn value(&self) -> &ValueCell<K>;
    /// The current comparator, if the node has one.
    fn comparator(&self) -> Option<Equals<K>>;
    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>>;
    /// Its code and comparator, behind the lock a run start takes once, for a node with a body.
    fn code(&self) -> Option<&Mutex<BodyAndComparator<K>>>;
}

impl Header {
    /// The node's header: the node itself, as the engine reaches it.
    #[inline]
    pub(crate) fn header(&self) -> &Header {
        self
    }

    /// Whether its value type is `()`: it is an effect.
    #[inline]
    pub(crate) fn is_effect(&self) -> bool {
        self.parts.is_effect()
    }

    /// Spawns a run task on the node's runtime.
    pub(crate) fn spawn_run(self: Arc<Self>) {
        let spawn: fn(NodeRef) = self.parts.run_spawner();
        spawn(self);
    }

    /// Runs the next run of a node whose body is synchronous here, as a plain call (spec §10.1, §11.4 step 4).
    #[inline]
    pub(crate) fn run_here(&self, node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns) {
        self.parts.run_here(node, weak, passed_on);
    }

    /// Whether it holds an async source block that has not started, and that no write has overtaken (spec §8).
    pub(crate) fn has_unstarted_block(&self) -> bool {
        self.parts.has_unstarted_block()
    }

    /// Calls `land` while its code and run id cannot be swapped: under its code's lock, where it has a body (spec §8).
    pub(crate) fn while_code_is_held(&self, land: &mut dyn FnMut()) {
        self.parts.while_code_is_held(land);
    }

    /// Its body, as `Any`: a node with a body's is a `BodyAndValue<K>`, which its runs reach.
    #[inline]
    pub(crate) fn typed_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self.parts.typed_any()
    }

    /// Compares `next`, emitted as its own value, with the current one by `equals`, its run's comparator (spec §6.4).
    pub(crate) fn compare_own(&self, next: &AnyValue, equals: &RunComparator) -> Comparison {
        self.parts.compare_own(self, next, equals)
    }

    /// Lands `next`, compared so, as an item of `run`, under the write lock; whether it changed the value, and what
    /// it displaced, to drop after the lock.
    pub(crate) fn land_own(&self, next: AnyValue, comparison: Comparison, run: &RunControl) -> (bool, DisplacedOwn) {
        self.parts.land_own(self, next, comparison, run)
    }

    /// Drops the value where the `disposed` option says so, and the code.
    pub(crate) fn release_payload(&self) {
        self.parts.release_payload(self);
    }
}

/// `node`, typed, if `K` is its value type; a keyed creation's reclaim recovers the value type so.
pub(crate) fn typed<K: NodeValue>(node: &NodeRef) -> Option<TypedNodeRef<K>> {
    let mut slot: Option<TypedNodeRef<K>> = None;
    node.parts.fill_typed_slot(node, &mut slot);
    slot
}

/// `node` as the record that ends in the parts `Parts`, if those are its parts.
#[allow(unsafe_code)]
fn with_parts<Parts: AnyNode>(node: &NodeRef) -> Option<Arc<HeaderRecord<Parts>>> {
    let parts: &dyn std::any::Any = &node.parts;
    if !parts.is::<Parts>() {
        return None;
    }
    let record: *const HeaderRecord<Parts> = Arc::into_raw(node.clone()).cast();
    // SAFETY: the record's parts are a `Parts`, so `node`'s allocation was made as an `Arc<HeaderRecord<Parts>>` and
    // erased since. The cast drops the pointer's vtable and nothing else, as `Arc::downcast` does.
    Some(unsafe { Arc::from_raw(record) })
}

impl<K: NodeValue> HeaderRecord<dyn TypedNode<K>> {
    /// The node's header: the node itself, as the engine reaches it.
    #[inline]
    pub(crate) fn header(&self) -> &Header {
        self
    }

    #[inline]
    pub(crate) fn value(&self) -> &ValueCell<K> {
        self.parts.value()
    }

    /// The current comparator, if the node has one.
    #[inline]
    pub(crate) fn comparator(&self) -> Option<Equals<K>> {
        self.parts.comparator()
    }

    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    #[inline]
    pub(crate) fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        self.parts.adopt_equals(equals)
    }

    /// Its code and comparator, behind the lock a run start takes once, for a node with a body.
    #[inline]
    pub(crate) fn code(&self) -> Option<&Mutex<BodyAndComparator<K>>> {
        self.parts.code()
    }
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
    TypedNode<Body::Value> for HeaderParts<Chroma, Inputs, Outputs, Body, Keyed>
{
    #[inline]
    fn value(&self) -> &ValueCell<Body::Value> {
        self.body.value()
    }

    #[inline]
    fn comparator(&self) -> Option<Equals<Body::Value>> {
        self.body.comparator()
    }

    #[inline]
    fn adopt_equals(&self, equals: Option<Equals<Body::Value>>) -> Option<Equals<Body::Value>> {
        self.body.adopt_equals(equals)
    }

    #[inline]
    fn code(&self) -> Option<&Mutex<BodyAndComparator<Body::Value>>> {
        self.body.code()
    }
}

/// Spawns a run task of `node`, whose value type is `K`, on its runtime; the task holds it weakly.
fn spawn_run<K: NodeValue>(node: NodeRef) {
    let runtime: Option<Handle> = node.runtime().cloned();
    let weak: WeakNodeRef = Arc::downgrade(&node);
    let future: crate::engine::run::future::RunFuture<K> = crate::engine::run::future::RunFuture::new(weak, &node);
    drop(node);
    crate::engine::exec::spawn::spawn(runtime.as_ref(), future, crate::engine::exec::spawn::RuntimeOrphan::Drop);
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> AnyNode
    for HeaderParts<Chroma, Inputs, Outputs, Body, Keyed>
{
    #[inline]
    fn is_effect(&self) -> bool {
        TypeId::of::<Body::Value>() == TypeId::of::<()>()
    }

    fn fill_typed_slot(&self, node: &NodeRef, slot: &mut dyn std::any::Any) {
        if let Some(slot) = slot.downcast_mut::<Option<TypedNodeRef<Body::Value>>>() {
            *slot = with_parts::<Self>(node).map(|node: Arc<HeaderRecord<Self>>| -> TypedNodeRef<Body::Value> { node });
        }
    }

    #[inline]
    fn typed_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        &self.body
    }

    fn compare_own(&self, header: &Header, next: &AnyValue, equals: &RunComparator) -> Comparison {
        let Some(next) = next.downcast_ref::<Body::Value>() else {
            panic!("lithia: an emit of a node's own value has the wrong type");
        };
        let Some(equals) = equals.downcast_ref::<Option<Equals<Body::Value>>>() else {
            unreachable!("lithia: a run compares its node's values with another node's comparator");
        };
        compare(header, self.body.value(), None, next, equals.as_ref())
    }

    fn land_own(
        &self,
        header: &Header,
        next: AnyValue,
        comparison: Comparison,
        run: &RunControl,
    ) -> (bool, DisplacedOwn) {
        // The emit made its box, and nothing else holds it.
        let Some(next) = next.downcast::<Body::Value>().ok().and_then(Arc::into_inner) else {
            unreachable!("lithia: an emitted value compared, and shared before it landed");
        };
        let mut displaced: Displaced<Body::Value> = Displaced::default();
        let changed: bool =
            land(header, self.body.value(), next, comparison, CommitOrigin::Item(run), &mut displaced).is_some();
        (changed, Box::new(move |runtime: Option<&Handle>| displaced.release(runtime)))
    }

    fn has_unstarted_block(&self) -> bool {
        self.body.code().is_some_and(|code: &Mutex<BodyAndComparator<Body::Value>>| {
            matches!(code.lock().body, Some(BodyCode::Once { .. }))
        })
    }

    fn while_code_is_held(&self, land: &mut dyn FnMut()) {
        let _code: Option<MutexGuard<'_, BodyAndComparator<Body::Value>>> =
            self.body.code().map(|code: &Mutex<BodyAndComparator<Body::Value>>| code.lock());
        land();
    }

    fn run_spawner(&self) -> fn(NodeRef) {
        spawn_run::<Body::Value>
    }

    fn run_here(&self, node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns) {
        crate::engine::run::future::run_plain::<Body::Value>(node, weak, passed_on);
    }

    fn release_payload(&self, header: &Header) {
        if header.shape.ghost_fails()
            && let Some(value) = self.body.value().replace(None)
        {
            crate::engine::lifetime::drops::drop_value(value, header.runtime());
        }
        let code: BodySlot<Body::Value> =
            self.body.code().and_then(|code: &Mutex<BodyAndComparator<Body::Value>>| code.lock().body.take());
        if let Some(code) = code {
            crate::engine::lifetime::drops::drop_later(code, header.runtime());
        }
        for output in header.outputs() {
            output.release(header.shape.ghost_fails(), header.runtime());
        }
    }
}

/// A reference to no node, what is left of a freed one: for tests.
#[cfg(test)]
pub(crate) fn dangling() -> WeakNodeRef {
    use crate::engine::graph::parts::{BodyAndValue, InputEdges, NoOutputs, NotKeyed, chroma};
    let weak: Weak<Node<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<u32>, NotKeyed>> = Weak::new();
    weak
}

/// Whose value a commit lands: a source write, which is a run of its own, or an item of a run.
pub(crate) enum CommitOrigin<'a, K: NodeValue> {
    /// A write to a node with this code, if it has a body: an async source, whose block the write overtakes.
    Write(Option<&'a Mutex<BodyAndComparator<K>>>),
    Item(&'a RunControl),
}

/// Values a commit displaced, dropped once the write lock is released.
pub(crate) struct Displaced<K: NodeValue> {
    /// A value `equals` or a superseded run discarded, or the old value a commit replaced in place.
    pub(crate) discarded: Option<K>,
    pub(crate) previous: Option<Arc<K>>,
    /// An async source block a write overtook before it started, which never runs (spec §7.3 item 5).
    pub(crate) overtaken_block: BodySlot<K>,
}

impl<K: NodeValue> Default for Displaced<K> {
    fn default() -> Displaced<K> {
        Displaced { discarded: None, previous: None, overtaken_block: None }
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
        if let Some(block) = self.overtaken_block {
            crate::engine::lifetime::drops::drop_later(block, runtime);
        }
    }
}

/// What an emit of a node's own value displaced, of any value type; called to drop it once the write lock is released.
pub(crate) type DisplacedOwn = Box<dyn FnOnce(Option<&Handle>)>;

/// The comparator a run took as it started, an `Option<Equals<K>>`, for the emits of a node of any value type `K`.
pub(crate) type RunComparator = std::rc::Rc<dyn std::any::Any>;

/// Largest value replaced inside its `Arc`: two moves of 1 KiB under the cell's lock cost about what a new
/// `Arc` costs outside it, and cover a store of 62 `u64` fields (spec §6.1, §11.4 step 1).
const IN_PLACE_LIMIT: usize = 1024;

/// Takes a change's stamp and makes it the version of the node and the stamp of each of its values `changed` lists;
/// called with the value cell's lock held, so no reader sees the new value before its stamp exists (spec §11.4 step 5).
#[inline]
pub(crate) fn stamp_version(header: &Header, changed: &[SubNode]) -> Stamp {
    let stamp: Stamp = crate::engine::graph::ids::next_stamp();
    debug_assert!(stamp > header.version.load(Ordering::Relaxed), "lithia: a node's version went back");
    // A sub-node's change stamp lands before the node's, which releases read after it (spec §7.6).
    for sub_node in changed {
        header.stamp_value(*sub_node, stamp);
    }
    // Readers load it with at least acquire ordering.
    header.version.store(stamp, Ordering::Release);
    stamp
}

/// `stamp_version` for a change of an output, `sub_node`: its `first`, which ends the output's own `Pending`, moves the
/// host-node's state stamp too, which a reader of the output's state reads (spec §3.7 rule 5, §7.6).
#[inline]
pub(crate) fn stamp_output(header: &Header, sub_node: SubNode, first: bool) -> Stamp {
    let stamp: Stamp = stamp_version(header, &[sub_node]);
    if first {
        header.stamps.set_state_or_error(SubNode::STATE, stamp);
    }
    stamp
}

/// How a value compares with the one it would replace: whether they are equal, the parts in which they differ, and
/// whether a reader shares the current one, which is then not replaced in place (spec §6.1, §6.4, §7.6).
pub(crate) struct Comparison {
    equal: bool,
    shared: bool,
    parts: crate::access::sub_nodes::SubNodeSet,
}

/// Compares `next` with `cell`'s value, `held` if loaded, by `equals`; without a comparator they always differ
/// (spec §6.4).
pub(crate) fn compare<K: NodeValue>(
    header: &Header,
    cell: &ValueCell<K>,
    held: Option<Ref<K>>,
    next: &K,
    equals: Option<&Equals<K>>,
) -> Comparison {
    let Some(equals) = equals else {
        drop(held);
        return Comparison { equal: false, shared: false, parts: header.every_part() };
    };
    // Compared on a clone, as the value cell's lock is held only for a clone, or a swap and its
    // stamp (spec §11.4 step 1); the clone goes before the value is replaced, which may then reuse its `Arc`.
    let Some(current) = held.or_else(|| cell.load()) else {
        return Comparison { equal: false, shared: true, parts: header.every_part() };
    };
    let _guard: ClosureGuard = ClosureGuard::enter();
    // A node with parts learns which changed, and a value is equal when none did (spec §7.6).
    let differs: Option<crate::access::sub_nodes::SubNodeSet> = equals.differs(&current, next);
    // Held by the cell and this clone, unless a reader shares it.
    Comparison {
        equal: differs.is_none(),
        shared: Ref::is_held_by_another_reader(&current),
        parts: differs.unwrap_or_default(),
    }
}

/// Commits `next` over `cell`'s value, `held` if loaded, under the write lock unless `equals` finds them equal; the
/// change's stamp and the sub-nodes it changed, the own value and the parts a diff names (spec §6.1, §6.4, §7.6).
pub(crate) fn commit<K: NodeValue>(
    header: &Header,
    cell: &ValueCell<K>,
    held: Option<Ref<K>>,
    next: K,
    commit: CommitOrigin<'_, K>,
    equals: Option<&Equals<K>>,
    displaced: &mut Displaced<K>,
) -> Option<(Stamp, SubNodesChanged)> {
    let comparison: Comparison = compare(header, cell, held, &next, equals);
    land(header, cell, next, comparison, commit, displaced)
}

/// Lands `next`, compared with `cell`'s value as `comparison` says, under the write lock; runs no user code, so what
/// is compared first lands whole. Its caller wakes the value's streams once its locks are released (`notify_changes`).
pub(crate) fn land<K: NodeValue>(
    header: &Header,
    cell: &ValueCell<K>,
    next: K,
    Comparison { equal, shared, parts }: Comparison,
    commit: CommitOrigin<'_, K>,
    displaced: &mut Displaced<K>,
) -> Option<(Stamp, SubNodesChanged)> {
    // An item is a success, equal or not: it ends `Pending` and clears the error (spec §3.4).
    if let CommitOrigin::Item(_) = commit {
        header.succeed(phase::PENDING);
    }
    if equal {
        displaced.discarded = Some(next);
        return None;
    }
    // A host-node's own value has a change stamp of its own, its outputs the others; a node a crate gives parts changes
    // its own value and the parts its diff names (spec §7.6).
    let host: bool = header.has_outputs();
    let mut changed: smallvec::SmallVec<[SubNode; 2]> = smallvec::smallvec![SubNode::NODE];
    if !host {
        changed.extend(parts.iter());
    }
    if let CommitOrigin::Write(code) = commit {
        if !host {
            // A write is a run whose only item is the new value: a success, which clears the error. It overtakes the
            // node's block, before the value shows, so a refresh made by whoever saw it brings a block that runs: one
            // under way the writer stops once the write has landed, and one that has not started never will, as its
            // start, under the write lock too, finds none (spec §7.3 item 5, §8).
            header.current_run.advance(Ordering::SeqCst);
            displaced.overtaken_block = code.and_then(|code: &Mutex<BodyAndComparator<K>>| code.lock().body.take());
            header.succeed(phase::PENDING | phase::FAILED);
        } else {
            // A host-node's body carries its behaviour, so a write neither stops it nor clears its
            // failure; it ends a pending host-node's `Pending`, an error with it (spec §3.4, §3.7 rule 4).
            header.succeed(phase::PENDING);
        }
    }
    let stamp: Stamp = replace(cell, next, shared, displaced, || stamp_version(header, &changed));
    if let CommitOrigin::Item(run) = commit {
        run.note_stamp(stamp);
    }
    Some((stamp, SubNodesChanged::Listed(changed)))
}

/// Stores `next` as the value, in place when no reader holds the current `Arc` and the old value
/// drops inline (spec §10.3), and calls `stamp` before the cell's lock is released (§11.4 step 5).
// Inlined into `land`, its one caller, so the stamp's closure costs no call.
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
        ValueCell::Word(cell) => return cell.store_then(Some(crate::engine::value_cell::to_bits(&next)), &stamp),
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

/// What landing an emit's outputs changed: the newest stamp, if any, the outputs whose streams to wake, and whether one
/// was emitted for the first time, which wakes the streams of its host-node's state (spec §3.7 rule 5).
pub(crate) struct LandedOutputs {
    pub(crate) newest: Stamp,
    touched: smallvec::SmallVec<[u32; 4]>,
    shown: bool,
}

impl LandedOutputs {
    /// Wakes the streams of what changed, once the write lock is released.
    pub(crate) fn announce(self, header: &Header) {
        let outputs: &[Arc<dyn AnyOutput>] = header.outputs();
        for index in self.touched {
            outputs[index as usize].notify();
        }
        if self.shown {
            header.stamps.wake();
        }
    }
}

/// Lands those of an emit's outputs that `differs` says change, together under the node's write lock, each stamped
/// under its cell's lock; what they displaced goes to `left` (spec §3.7 rules 2, 3, §11.4 step 5).
pub(crate) fn land_outputs(
    header: &Header,
    emits: &mut Emits,
    differs: EmitsThatDiffer,
    left: &mut DisplacedOutputs,
) -> LandedOutputs {
    let mut landed: LandedOutputs =
        LandedOutputs { newest: Stamp::NONE, touched: smallvec::SmallVec::new(), shown: false };
    land_together(
        header.outputs(),
        emits,
        differs,
        left,
        |cell: &dyn AnyOutput, emit: Emit, left: &mut DisplacedOutputs| {
            let sub_node: SubNode = SubNode::part_at(emit.index);
            let first: bool = !cell.is_emitted();
            landed.newest = cell.land_any(emit.value, left, &|| stamp_output(header, sub_node, first));
            landed.touched.push(emit.index);
            landed.shown |= first;
        },
    );
    landed
}

#[cfg(all(test, target_pointer_width = "64", not(lithia_loom)))]
mod tests {
    use super::Node;
    use crate::engine::graph::parts::{
        BodyAndValue, InputEdges, KeyAndCapturedInputs, NamedOutputs, NoBody, NoInputs, NoOutputs, NotKeyed, chroma,
    };
    use std::mem::size_of;

    /// What a record of type `R` asks the allocator for: the record and its `Arc`'s two counts.
    fn allocation<R>() -> usize {
        size_of::<R>() + 2 * size_of::<usize>()
    }

    /// The allocations of the record `node!`'s form `$chroma, $inputs, $body` makes, with and without outputs and a key.
    macro_rules! every_shape {
        ($form:literal, $chroma:ty, $inputs:ty, $body:ty) => {
            [
                ($form, allocation::<Node<$chroma, $inputs, NoOutputs, $body, NotKeyed>>()),
                ($form, allocation::<Node<$chroma, $inputs, NoOutputs, $body, KeyAndCapturedInputs>>()),
                ($form, allocation::<Node<$chroma, $inputs, NamedOutputs, $body, NotKeyed>>()),
                ($form, allocation::<Node<$chroma, $inputs, NamedOutputs, $body, KeyAndCapturedInputs>>()),
            ]
        };
    }

    /// Every record a `node!` form makes is a small request to glibc's allocator, which keeps requests of 1 032 bytes
    /// or less in its per-thread cache: at most 1 040 bytes with the `Arc`'s counts.
    #[test]
    fn every_record_stays_within_the_allocators_cached_requests() {
        let records: [[(&str, usize); 4]; 4] = [
            every_shape!("plain source", chroma::Sync, NoInputs, NoBody<u64>),
            every_shape!("async source", chroma::Async, NoInputs, BodyAndValue<u64>),
            every_shape!("synchronous derived node", chroma::Sync, InputEdges, BodyAndValue<u64>),
            every_shape!("async derived node", chroma::Async, InputEdges, BodyAndValue<u64>),
        ];
        for (form, bytes) in records.into_iter().flatten() {
            assert!(bytes <= 1_040, "a {form}'s allocation is {bytes} bytes, above the 1 040 allowed");
        }
    }

    /// Prints each form's record and its parts, for the layout stage's supporting figures:
    /// `cargo test -p lithia-core --lib record_sizes -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints sizes; asserts nothing"]
    fn record_sizes() {
        use crate::engine::graph::header::{CreatedInRun, Sustainers};
        use crate::engine::graph::parts::AsyncBlock;
        use crate::engine::graph::scheduling::{CreatorState, RunSchedule, SchedulingState};
        let arc: usize = 2 * size_of::<usize>();
        println!(
            "plain source {} (+{arc})",
            size_of::<Node<chroma::Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>>()
        );
        println!(
            "async source {} (+{arc})",
            size_of::<Node<chroma::Async, NoInputs, NoOutputs, BodyAndValue<u64>, NotKeyed>>()
        );
        println!(
            "synchronous derived {} (+{arc})",
            size_of::<Node<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<u64>, NotKeyed>>()
        );
        println!(
            "async derived {} (+{arc})",
            size_of::<Node<chroma::Async, InputEdges, NoOutputs, BodyAndValue<u64>, NotKeyed>>()
        );
        println!("SchedulingState {}", size_of::<SchedulingState>());
        println!("RunSchedule {}", size_of::<RunSchedule>());
        println!("Inputs {}", size_of::<InputEdges>());
        println!("AsyncBlock {}", size_of::<AsyncBlock>());
        println!("Sustainers {}", size_of::<Sustainers>());
        println!("CreatedInRun {}", size_of::<CreatedInRun>());
        println!("Keyed {}", size_of::<KeyAndCapturedInputs>());
        println!("CreatorState {}", size_of::<CreatorState>());
        println!("Body<u64> {}", size_of::<BodyAndValue<u64>>());
        println!("NoBody<u64> {}", size_of::<NoBody<u64>>());
        println!("Place<u64> {}", size_of::<crate::engine::graph::place::ValueLocation<u64>>());
        println!("SourceHandle<u64> {}", size_of::<crate::api::handle::SourceHandle<u64>>());
    }

    /// A node's value lives outside its record, so every value type's record of one form is the same size.
    #[test]
    fn a_node_record_is_the_same_size_for_every_value_type() {
        type Big = [u8; 4096];
        assert_eq!(
            size_of::<Node<chroma::Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>>(),
            size_of::<Node<chroma::Sync, NoInputs, NoOutputs, NoBody<Big>, NotKeyed>>()
        );
        assert_eq!(
            size_of::<Node<chroma::Async, NoInputs, NoOutputs, BodyAndValue<u64>, NotKeyed>>(),
            size_of::<Node<chroma::Async, NoInputs, NoOutputs, BodyAndValue<Big>, NotKeyed>>()
        );
        assert_eq!(
            size_of::<Node<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<u64>, NotKeyed>>(),
            size_of::<Node<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<Big>, NotKeyed>>()
        );
    }
}
