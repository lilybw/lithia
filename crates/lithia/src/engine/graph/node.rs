// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The node record behind every handle, and how it is reached whatever its parts (spec §5).

use std::any::{Any, TypeId};
use std::future::Future;
use std::marker::PhantomData;
use std::mem::offset_of;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use crate::engine::sync::{Mutex, MutexGuard};
use crate::engine::value_cell::ValueCell;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::NodeValue;
use crate::access::sub_nodes::{SubNode, SubNodeSet};
use crate::api::options::Equals;
use crate::engine::diag::Diagnostics;
use crate::engine::exec::fast_path::BackToBackRuns;
use crate::engine::graph::async_block::{AsyncBlock, BlockAndComparator, BlockHeldInPlace};
use crate::engine::graph::chain::Chain;
use crate::engine::graph::identity::Identity;
use crate::engine::graph::ids::{NodeId, RunId, Stamp};
use crate::engine::graph::keyed::Key;
use crate::engine::graph::landing::{Comparison, Displaced, DisplacedOwn, RunComparator, compare, land};
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::linked_fields::FieldsFailingWithTheHost;
use crate::engine::graph::load::DroppedLoads;
use crate::engine::graph::outputs::AnyValue;
use crate::engine::graph::parts::{
    BodyPart, ChromaPart, Edge, InputEdges, InputsPart, KeyAndCapturedInputs, KeyedPart, NamedOutputs, NoBody,
    NoInputs, NoOutputs, NotKeyed, OptionalPart, OutputsPart, ReplacedCode, StartedRun, WriteTargets, chroma,
};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::{Scheduling, SchedulingLockGuard};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::run::control::RunControl;
use crate::engine::run::load::UnstartedLoad;

/// The record of any node: what every node shares, a field per domain, then one field per part of `node!`'s syntax and
/// the one that follows from its body (spec §4.5, §5). Its `Drop`, which frees it, is `lifetime::teardown`'s.
// In the order written, so what every node shares, and its value, stand at the same place in each: `shared_fields!`.
#[repr(C)]
pub(crate) struct Node<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> {
    pub(crate) identity: Identity,
    pub(crate) visible_state: VisibleState,
    pub(crate) scheduling: Scheduling,
    pub(crate) lifetime: Lifetime,
    pub(crate) diagnostics: Diagnostics,
    /// Its value and comparator, and the code or the block it runs, if it has a body.
    pub(crate) body: Body,
    pub(crate) inputs: Inputs,
    pub(crate) outputs: Outputs,
    pub(crate) keyed: Keyed,
    pub(crate) write_targets: Body::WriteTargets,
    /// The body's chroma holds nothing: it says how the body runs.
    pub(crate) chroma: PhantomData<Chroma>,
}

/// Strong, type-erased reference to a node.
pub(crate) type NodeRef = Arc<dyn AnyNode>;
/// Weak, type-erased reference to a node.
pub(crate) type WeakNodeRef = Weak<dyn AnyNode>;
/// Strong reference to a node of a known value type, whatever its parts.
pub(crate) type TypedNodeRef<K> = Arc<dyn TypedNode<K>>;
/// Weak reference to a node of a known value type, whatever its parts.
pub(crate) type WeakTypedNodeRef<K> = Weak<dyn TypedNode<K>>;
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

/// The code a derived node's body runs. The value it returns is its run's last item; one that `emits` may
/// return none (spec §3.6).
pub(crate) enum BodyCode<K: NodeValue> {
    /// A synchronous body.
    Sync { call: SyncFn<K>, emits: bool },
    /// An async body.
    Async { future: AsyncFn<K>, emits: bool },
}

// Written, as a derived one asks `K` to be `Clone`: each run of the node shares its code.
impl<K: NodeValue> Clone for BodyCode<K> {
    fn clone(&self) -> BodyCode<K> {
        match self {
            BodyCode::Sync { call, emits } => BodyCode::Sync { call: call.clone(), emits: *emits },
            BodyCode::Async { future, emits } => BodyCode::Async { future: future.clone(), emits: *emits },
        }
    }
}

/// What a derived node runs and compares with, behind one lock that a run start takes once (spec §11.4 step 1).
pub(crate) struct BodyAndComparator<K: NodeValue> {
    /// Taken on disposal; a reclaiming creation replaces it.
    pub(crate) body: BodySlot<K>,
    /// Empty without `equals`; a reclaiming creation replaces it (spec §10.1, Keyed nodes).
    pub(crate) equals: Option<Equals<K>>,
}

/// Keeps `AnyNode` to one type: private, so nothing outside this file can implement it.
mod only_the_record {
    /// A node's record: `Node`, whatever its parts, and nothing else.
    pub trait IsTheNodeRecord {}
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
    only_the_record::IsTheNodeRecord for Node<Chroma, Inputs, Outputs, Body, Keyed>
{
}

/// The record with the fewest parts and a value of type `K`: its shared fields and value stand where every node's do.
type SmallestNode<K> = Node<chroma::Sync, NoInputs, NoOutputs, NoBody<K>, NotKeyed>;

/// How far into its record every node holds a `Field`: made below, for the shared fields and the value alone.
struct FieldOffset<Field>(usize, PhantomData<fn() -> Field>);

impl<Field> FieldOffset<Field> {
    /// The field of `node`, read in place.
    #[inline(always)]
    #[allow(unsafe_code)]
    fn in_node<Erased: ?Sized + only_the_record::IsTheNodeRecord>(self, node: &Erased) -> &Field {
        // SAFETY: `node` is a `Node`, the one type that is an `IsTheNodeRecord`. Every `Node` holds a `Field` at this
        // offset: `repr(C)` lays its fields out in the order written, and none before this one depends on its
        // parameters, which `behind_a_handle` asserts at compile time for each node made: it is the one place a record
        // goes behind an `Arc`. For the value, `TypedNode<K>` is implemented with `K` the body's value type alone.
        unsafe { &*std::ptr::from_ref(node).cast::<u8>().add(self.0).cast::<Field>() }
    }
}

/// Gives a type-erased node each field every node shares, by the field's name, read where it stands in the record:
/// `node.lifetime().anchors` is `anchors` in the record's `lifetime` (spec §5).
macro_rules! shared_fields {
    ($($field:ident: $domain:ty),* $(,)?) => {
        impl dyn AnyNode {
            $(#[inline(always)]
            pub(crate) fn $field(&self) -> &$domain {
                const OFFSET: FieldOffset<$domain> = {
                    // Fails to compile, at the field, unless it is a `$domain`.
                    let _: fn(&SmallestNode<()>) -> &$domain = |node: &SmallestNode<()>| &node.$field;
                    FieldOffset(offset_of!(SmallestNode<()>, $field), PhantomData)
                };
                OFFSET.in_node(self)
            })*
        }

        impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
            Node<Chroma, Inputs, Outputs, Body, Keyed>
        {
            /// Fails to compile for a node one of whose shared fields, or whose value, stands elsewhere than every
            /// other's.
            const FIELDS_STAND_WHERE_ERASED_NODES_READ_THEM: () = {
                $(assert!(
                    offset_of!(Self, $field) == offset_of!(SmallestNode<()>, $field),
                    concat!("lithia: `", stringify!($field), "` stands elsewhere in some nodes")
                );)*
                assert!(
                    offset_of!(Self, body) + Body::VALUE_OFFSET == offset_of!(SmallestNode<Body::Value>, body.value),
                    "lithia: the value stands elsewhere in some nodes"
                );
            };
        }
    };
}

shared_fields! {
    identity: Identity,
    visible_state: VisibleState,
    scheduling: Scheduling,
    lifetime: Lifetime,
    diagnostics: Diagnostics,
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
    Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    /// The node behind the pointer every handle and edge shares.
    #[inline]
    pub(crate) fn behind_a_handle(self) -> TypedNodeRef<Body::Value> {
        const { Self::FIELDS_STAND_WHERE_ERASED_NODES_READ_THEM };
        Arc::new(self)
    }
}

/// A node of any value type, whatever its parts: what the engine reaches a node through.
pub(crate) trait AnyNode: only_the_record::IsTheNodeRecord + Send + Sync + Any {
    /// Its edges to its parents, for a node with inputs: a derived node.
    fn inputs(&self) -> Option<&InputEdges>;
    /// Whether it has a body, which runs: a node without one is a plain source (spec §3.1).
    fn has_body(&self) -> bool;
    /// Whether its body is synchronous, so its runs may take the fast path (spec §11.4, step 4).
    fn body_is_sync(&self) -> bool;
    /// Whether it has named outputs: it is a host-node (spec §3.7).
    fn has_outputs(&self) -> bool;
    /// Its outputs and the stamp of its own value, for a host-node.
    fn named_outputs(&self) -> Option<&NamedOutputs>;
    /// The fields that are nodes of their own and fail with it, if it may have any (spec §9.2).
    fn fields_failing_with_the_host(&self) -> Option<&FieldsFailingWithTheHost>;
    /// The nodes its body may write; none for a node without a body (spec §7.4).
    fn write_targets(&self) -> &[WeakNodeRef];
    /// Whether it has an async body and no inputs: an async source, fed by its block (spec §8).
    fn is_async_source(&self) -> bool;
    /// A keyed node's key and what a reclaiming creation is compared against (spec §10.1, Keyed nodes).
    fn keyed(&self) -> Option<&KeyAndCapturedInputs>;
    /// Whether its value type is `()`: it is an effect.
    fn is_effect(&self) -> bool;
    /// Spawns a run task on the node's runtime.
    fn spawn_run(self: Arc<Self>);
    /// Runs the next run of a node whose body is synchronous here, as a plain call: borrows `node`, this node, takes
    /// over `weak`, and uses what the run before `passed_on`, leaving its own (spec §10.1, §11.4 step 4).
    fn run_here(&self, node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns);
    /// Whether it holds an async source block that has not started, and that no write has overtaken (spec §8).
    fn has_unstarted_block(&self) -> bool;
    /// `AsyncBlock::leave_alone` of an async source's block; false for any other node.
    fn refused_block_leaves_alone(&self, refused: RunId, window: &Arc<PropagationWindow>) -> bool;
    /// Calls `act` if `run` is its current run, or, with none given, if what `written` names, an output or the node, was not
    /// disposed: an async source's block is held in place, and given for a write of its own value (spec §7.3, §8, §10.5).
    fn while_run_is_current(
        &self,
        run: Option<&RunControl>,
        written: Option<u32>,
        act: &mut dyn FnMut(Option<&mut dyn BlockHeldInPlace>),
    );
    /// Its body, as `Any`: a `BodyAndValue<K>` or an `AsyncBlock<K>` for a node with a body, which a reclaim reaches.
    fn body_as_any(&self) -> &(dyn Any + Send + Sync);
    /// A copy of its current comparator, for a value that arrives once the body has run.
    fn own_comparator(&self) -> RunComparator;
    /// Compares `next`, emitted as its own value, with the current one by `equals`, its run's comparator (spec §6.4).
    fn compare_own(&self, next: &AnyValue, equals: &RunComparator) -> Comparison;
    /// Lands `next`, compared so, as an item, under the write lock; its stamp if it changed the value, and what it
    /// displaced, to drop after the lock.
    fn land_own(&self, next: AnyValue, comparison: Comparison) -> (Option<Stamp>, DisplacedOwn);
    /// Drops its own value.
    fn release_own_value(&self);
    /// Stops the code and drops it: a block's lease ends.
    fn release_code(&self);
    /// The loads its outputs still await of a block whose code was released before it started (spec §3.6, §10.5).
    fn take_unstarted_loads(&self) -> Vec<UnstartedLoad>;
    /// Puts itself, typed, into `slot` if `slot` is an `Option<TypedNodeRef<K>>` of its value type `K`; a keyed
    /// creation's reclaim recovers the value type so, whatever the node's parts.
    fn fill_typed_slot(self: Arc<Self>, slot: &mut dyn Any);
}

/// A node of value type `K`, whatever its parts: what a handle holds.
pub(crate) trait TypedNode<K: NodeValue>: AnyNode {
    /// The current comparator, if the node has one.
    fn comparator(&self) -> Option<Equals<K>>;
    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>>;
    /// Its block, for an async source.
    fn async_block(&self) -> Option<&AsyncBlock<K>>;
    /// Starts a run of its body, which enters `Pending`: what the run takes, or `None` if nothing is left to run.
    fn start(&self) -> Option<StartedRun<K>>;
}

impl dyn AnyNode {
    /// The node, borrowed from any reference to it.
    #[inline]
    pub(crate) fn as_node(&self) -> &dyn AnyNode {
        self
    }

    /// Whether it has inputs: a derived node (spec §3.1).
    #[inline]
    pub(crate) fn is_derived(&self) -> bool {
        self.inputs().is_some()
    }

    /// Whether `run` is its current run, whose items land: neither superseded, nor a block a write or a keyed refresh
    /// replaced, nor a ghost's; a failure of the node ends none (spec §7.3 item 4, §8, §9.2, §10.5).
    #[inline]
    pub(crate) fn is_current(&self, run: &RunControl) -> bool {
        !run.is_cancelled()
            && self.scheduling().current_run.load(Ordering::SeqCst) == run.id()
            && !self.visible_state().is_ghost()
    }

    /// Its parents, under their lock, for a node with inputs; `None` inside once disposal took them.
    #[inline]
    pub(crate) fn lock_parents(&self) -> Option<MutexGuard<'_, Option<Parents>>> {
        self.inputs().map(|inputs: &InputEdges| inputs.parents.lock())
    }

    /// Its edges to its parents, sorted; empty for a node without inputs (spec §7.6).
    #[inline]
    pub(crate) fn edges(&self) -> &[Edge] {
        self.inputs().map_or(&[], |inputs: &InputEdges| &inputs.edges)
    }

    /// Where its chain of single parents begins: its own, for a node without inputs (spec §7.2, Framing).
    #[inline]
    pub(crate) fn chain_root(&self) -> &Chain {
        static OWN: Chain = Chain::Root;
        self.inputs().map_or(&OWN, |inputs: &InputEdges| &inputs.chain_root)
    }

    /// A keyed node's key.
    #[inline]
    pub(crate) fn key(&self) -> Option<&Key> {
        self.keyed().and_then(|keyed: &KeyAndCapturedInputs| keyed.key.as_ref())
    }

    /// The keyed part of a node that its key found again.
    pub(crate) fn reclaimed_by_key(&self) -> &KeyAndCapturedInputs {
        self.keyed().expect("lithia: a node reclaimed by its key has one")
    }

    /// The lineage its runs' creations descend from: its own, or one under its id for a top-level node.
    pub(crate) fn lineage_root(&self) -> Arc<Lineage> {
        if let Some(lineage) = self.lifetime().lineage() {
            return lineage.clone();
        }
        let mut guard: SchedulingLockGuard<'_> = self.scheduling().lock();
        guard.creations_mut().root_lineage.get_or_insert_with(|| Lineage::root(self.identity().writer)).clone()
    }

    /// Its outputs, empty unless it is a host-node (spec §3.7, §7.6).
    #[inline]
    pub(crate) fn outputs(&self) -> &[std::sync::Arc<dyn crate::engine::graph::outputs::AnyOutput>] {
        self.named_outputs().map_or(&[], |outputs: &NamedOutputs| &outputs.cells)
    }

    /// The stamp of the last change of its sub-node `sub_node`: its own value's, which is its version unless it is a
    /// host-node, its state's or error's, or a part's; none for a part it lacks (spec §7.6).
    #[inline]
    pub(crate) fn sub_node_stamp(&self, sub_node: SubNode) -> Stamp {
        let outputs: Option<&NamedOutputs> = self.named_outputs();
        if let Some((output, state_or_error)) = sub_node.state_or_error_of_output() {
            return self.visible_state_of(Some(output)).stamps.stamp(state_or_error);
        }
        match (sub_node, sub_node.part_index(), outputs) {
            (SubNode::NODE, _, Some(outputs)) => outputs.own.load(Ordering::Acquire),
            (SubNode::NODE, _, None) => self.visible_state().version.load(Ordering::Acquire),
            (_, Some(index), Some(outputs)) => outputs.cells.get(index as usize).map_or(
                Stamp::NONE,
                |cell: &std::sync::Arc<dyn crate::engine::graph::outputs::AnyOutput>| {
                    cell.visible_state().version.load(Ordering::Acquire)
                },
            ),
            _ => self.visible_state().stamps.stamp(sub_node),
        }
    }

    /// Records `stamp` as the last change of `sub_node`, one of its values: a host-node's own value or a part; a node
    /// that is no host-node keeps its own value's in its version alone (spec §7.6). Called under its write lock.
    #[inline]
    pub(crate) fn stamp_value(&self, sub_node: SubNode, stamp: Stamp) {
        let outputs: Option<&NamedOutputs> = self.named_outputs();
        match (sub_node, sub_node.part_index(), outputs) {
            (SubNode::NODE, _, Some(outputs)) => outputs.own.store(stamp, Ordering::Release),
            (SubNode::NODE, _, None) => {}
            (_, Some(index), Some(outputs)) => {
                if let Some(cell) = outputs.cells.get(index as usize) {
                    cell.visible_state().version.store(stamp, Ordering::Release);
                }
            }
            (_, Some(_), None) => self.visible_state().stamps.set_part(sub_node, stamp),
            // A stabilization alone moves a state's or an error's.
            _ => {}
        }
    }

    /// Its own value and the parts of that value; an output is a node of its own, and none of them (spec §7.6).
    pub(crate) fn own_value(&self) -> smallvec::SmallVec<[SubNode; 2]> {
        let parts: u8 = if self.named_outputs().is_some() { 0 } else { self.visible_state().stamps.parts() };
        std::iter::once(SubNode::NODE).chain((0..u32::from(parts)).map(SubNode::part_at)).collect()
    }

    /// The index of its edge to `parent`'s sub-node `sub_node`, if it reads it (spec §7.6).
    pub(crate) fn edge_index(&self, parent: NodeId, sub_node: SubNode) -> Option<usize> {
        self.edges().binary_search(&Edge { parent, sub_node }).ok()
    }
}

impl<K: NodeValue> dyn TypedNode<K> {
    /// The node's value, read where it stands in the record.
    #[inline(always)]
    pub(crate) fn value(&self) -> &ValueCell<K> {
        const { FieldOffset::<ValueCell<K>>(offset_of!(SmallestNode<K>, body.value), PhantomData) }.in_node(self)
    }

    /// The node, whatever its value type.
    #[inline]
    pub(crate) fn as_node(&self) -> &dyn AnyNode {
        self
    }
}

/// `node`, typed, if `K` is its value type; a keyed creation's reclaim recovers the value type so.
pub(crate) fn typed<K: NodeValue>(node: &NodeRef) -> Option<TypedNodeRef<K>> {
    let mut slot: Option<TypedNodeRef<K>> = None;
    node.clone().fill_typed_slot(&mut slot);
    slot
}

/// Spawns a run task of `node`, whose value type is `K`, on its runtime; the task holds it weakly.
fn spawn_run<K: NodeValue>(node: NodeRef) {
    let runtime: Option<Handle> = node.identity().runtime.clone();
    let weak: WeakNodeRef = Arc::downgrade(&node);
    let future: crate::engine::run::future::RunFuture<K> =
        crate::engine::run::future::RunFuture::new(weak, node.identity());
    drop(node);
    crate::engine::exec::spawn::spawn(runtime.as_ref(), future, crate::engine::exec::spawn::RuntimeOrphan::Drop);
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart> AnyNode
    for Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    #[inline]
    fn inputs(&self) -> Option<&InputEdges> {
        self.inputs.get()
    }

    #[inline]
    fn has_body(&self) -> bool {
        Body::HAS_BODY
    }

    #[inline]
    fn body_is_sync(&self) -> bool {
        Chroma::SYNC && Body::HAS_BODY
    }

    #[inline]
    fn has_outputs(&self) -> bool {
        self.outputs.get().is_some()
    }

    #[inline]
    fn named_outputs(&self) -> Option<&NamedOutputs> {
        self.outputs.get()
    }

    fn fields_failing_with_the_host(&self) -> Option<&FieldsFailingWithTheHost> {
        self.outputs.fields_failing_with_the_host()
    }

    #[inline]
    fn write_targets(&self) -> &[WeakNodeRef] {
        self.write_targets.get().map_or(&[], |targets: &WriteTargets| &targets.0)
    }

    #[inline]
    fn is_async_source(&self) -> bool {
        self.body.async_block().is_some()
    }

    #[inline]
    fn keyed(&self) -> Option<&KeyAndCapturedInputs> {
        self.keyed.get()
    }

    #[inline]
    fn is_effect(&self) -> bool {
        TypeId::of::<Body::Value>() == TypeId::of::<()>()
    }

    fn spawn_run(self: Arc<Self>) {
        spawn_run::<Body::Value>(self);
    }

    fn run_here(&self, node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns) {
        crate::engine::run::future::run_plain::<Body::Value>(node, weak, passed_on);
    }

    fn has_unstarted_block(&self) -> bool {
        self.body.async_block().is_some_and(AsyncBlock::is_unstarted)
    }

    fn refused_block_leaves_alone(&self, refused: RunId, window: &Arc<PropagationWindow>) -> bool {
        self.body.async_block().is_some_and(|block: &AsyncBlock<Body::Value>| -> bool {
            block.leave_alone(&self.scheduling.current_run, refused, window)
        })
    }

    fn while_run_is_current(
        &self,
        run: Option<&RunControl>,
        written: Option<u32>,
        act: &mut dyn FnMut(Option<&mut dyn BlockHeldInPlace>),
    ) {
        let mut in_place: Option<MutexGuard<'_, BlockAndComparator<Body::Value>>> =
            self.body.async_block().map(AsyncBlock::lock);
        let node: &dyn AnyNode = self;
        if run.map_or(!node.visible_state_of(written).is_ghost(), |run: &RunControl| node.is_current(run)) {
            act(in_place
                .as_deref_mut()
                .filter(|_: &&mut BlockAndComparator<Body::Value>| written.is_none())
                .map(|block: &mut BlockAndComparator<Body::Value>| -> &mut dyn BlockHeldInPlace { block }));
        }
    }

    #[inline]
    fn body_as_any(&self) -> &(dyn Any + Send + Sync) {
        &self.body
    }

    fn own_comparator(&self) -> RunComparator {
        std::rc::Rc::new(self.body.comparator())
    }

    fn compare_own(&self, next: &AnyValue, equals: &RunComparator) -> Comparison {
        let Some(next) = next.downcast_ref::<Body::Value>() else {
            panic!("lithia: an emit of a node's own value has the wrong type");
        };
        let Some(equals) = equals.downcast_ref::<Option<Equals<Body::Value>>>() else {
            unreachable!("lithia: a run compares its node's values with another node's comparator");
        };
        compare(self, self.body.value(), None, next, equals.as_ref())
    }

    fn land_own(&self, next: AnyValue, comparison: Comparison) -> (Option<Stamp>, DisplacedOwn) {
        // The emit made its box, and nothing else holds it.
        let Some(next) = next.downcast::<Body::Value>().ok().and_then(Arc::into_inner) else {
            unreachable!("lithia: an emitted value compared, and shared before it landed");
        };
        let mut displaced: Displaced<Body::Value> = Displaced::default();
        let stamp: Option<Stamp> = land(self, self.body.value(), next, comparison, &mut displaced)
            .map(|(stamp, _): (Stamp, SubNodeSet)| stamp);
        (stamp, Box::new(move |runtime: Option<&Handle>| displaced.release(runtime)))
    }

    fn release_own_value(&self) {
        if let Some(value) = self.body.value().replace(None) {
            crate::engine::lifetime::drops::drop_value(value, self.identity.runtime());
        }
    }

    fn release_code(&self) {
        let mut dropped: DroppedLoads = DroppedLoads::default();
        let code: Body::Code = self.body.replace_code(self, Body::Code::default(), &mut dropped);
        if let Some(code) = code.stop() {
            crate::engine::lifetime::drops::drop_later(code, self.identity.runtime());
        }
        dropped.wake();
    }

    fn take_unstarted_loads(&self) -> Vec<UnstartedLoad> {
        self.body.async_block().map(AsyncBlock::take_unstarted_loads).unwrap_or_default()
    }

    fn fill_typed_slot(self: Arc<Self>, slot: &mut dyn Any) {
        if let Some(slot) = slot.downcast_mut::<Option<TypedNodeRef<Body::Value>>>() {
            *slot = Some(self);
        }
    }
}

impl<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>
    TypedNode<Body::Value> for Node<Chroma, Inputs, Outputs, Body, Keyed>
{
    #[inline]
    fn comparator(&self) -> Option<Equals<Body::Value>> {
        self.body.comparator()
    }

    #[inline]
    fn adopt_equals(&self, equals: Option<Equals<Body::Value>>) -> Option<Equals<Body::Value>> {
        self.body.adopt_equals(equals)
    }

    #[inline]
    fn async_block(&self) -> Option<&AsyncBlock<Body::Value>> {
        self.body.async_block()
    }

    #[inline]
    fn start(&self) -> Option<StartedRun<Body::Value>> {
        self.body.start(self)
    }
}

/// A reference to no node, what is left of a freed one: for tests.
#[cfg(test)]
pub(crate) fn dangling() -> WeakNodeRef {
    let weak: Weak<Node<chroma::Sync, InputEdges, NoOutputs, NoBody<u32>, NotKeyed>> = Weak::new();
    weak
}

#[cfg(all(test, target_pointer_width = "64", not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::graph::keyed::LastGivenValues;
    use crate::engine::graph::lifetime::CreatedInRun;
    use crate::engine::graph::parts::BodyAndValue;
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
            every_shape!("async source", chroma::Async, NoInputs, AsyncBlock<u64>),
            every_shape!("synchronous derived node", chroma::Sync, InputEdges, BodyAndValue<u64>),
            every_shape!("async derived node", chroma::Async, InputEdges, BodyAndValue<u64>),
        ];
        for (form, bytes) in records.into_iter().flatten() {
            assert!(bytes <= 1_040, "a {form}'s allocation is {bytes} bytes, above the 1 040 allowed");
        }
    }

    /// Every `node!` form's record, reached erased, gives the fields and the value its own fields hold: the in-place
    /// reads stay inside the record and find each field where it stands, whatever the parts and the value's alignment.
    #[test]
    fn an_erased_node_reads_the_fields_its_record_holds() {
        /// A value aligned to more than any field of the record.
        #[derive(Clone, Copy, Debug, PartialEq)]
        #[repr(align(64))]
        struct Aligned([u8; 64]);

        fn check<K: NodeValue + Copy + PartialEq + std::fmt::Debug>(node: TypedNodeRef<K>, value: K) {
            let erased: NodeRef = node.clone();
            assert!(std::ptr::eq(node.as_node().identity(), erased.identity()));
            let id: NodeId = erased.identity().id;
            assert_eq!(erased.identity().site.line, crate::engine::fixtures::SITE.line);
            // A write through each domain is read back through the record, and leaves its neighbours alone.
            erased.visible_state().phase.store(5, Ordering::SeqCst);
            erased.scheduling().current_run.store(crate::engine::graph::ids::RunId::FIRST, Ordering::SeqCst);
            erased.lifetime().captured.store(7, Ordering::SeqCst);
            erased.diagnostics().under_way.store(true, Ordering::SeqCst);
            assert_eq!(node.value().load().as_deref(), Some(&value));
            assert_eq!(node.as_node().visible_state().phase.load(Ordering::SeqCst), 5);
            assert_eq!(node.as_node().lifetime().captured.load(Ordering::SeqCst), 7);
            assert_eq!(erased.identity().id, id);
            assert!(erased.scheduling().lock().run_state().is_some() == erased.has_body());
            erased.visible_state().phase.store(0, Ordering::SeqCst);
        }

        fn record<Chroma: ChromaPart, Inputs: InputsPart, Outputs: OutputsPart, Body: BodyPart, Keyed: KeyedPart>(
            value: Body::Value,
        ) -> TypedNodeRef<Body::Value> {
            use crate::engine::graph::scope::Scope;
            use crate::engine::graph::sub_nodes::SubNodeStamps;
            let id: NodeId = crate::engine::graph::ids::next_node_id();
            let scope: Arc<Scope> = Scope::new();
            scope.node_created();
            Node::<Chroma, Inputs, Outputs, Body, Keyed> {
                identity: Identity {
                    id,
                    site: &crate::engine::fixtures::SITE,
                    writer: crate::engine::graph::ids::WriterId::node(id),
                    scope,
                    runtime: None,
                    shape: crate::api::options::Policies::new(),
                },
                visible_state: VisibleState::new(false, SubNodeStamps::new(0, false)),
                scheduling: Scheduling::new(Body::HAS_BODY, Body::RUN_AT_CREATION),
                lifetime: Lifetime::new(
                    CreatedInRun { creator: None, lineage: None, held_by: Mutex::new(None) },
                    0,
                    false,
                ),
                diagnostics: Diagnostics::new(false),
                body: Body::new(value, Body::Code::default(), None),
                inputs: OptionalPart::made(|| InputEdges {
                    parents: Mutex::new(None),
                    edges: Box::new([]),
                    chain_root: Chain::Root,
                }),
                outputs: OptionalPart::made(|| NamedOutputs {
                    own: crate::engine::graph::ids::AtomicBitsCell::new(Stamp::NONE),
                    cells: Box::new([]),
                }),
                keyed: OptionalPart::made(|| KeyAndCapturedInputs {
                    key: None,
                    captured: Mutex::new(None),
                    last_given: Mutex::new(LastGivenValues::default()),
                    value_type: TypeId::of::<Body::Value>(),
                }),
                write_targets: OptionalPart::made(|| WriteTargets(Box::new([]))),
                chroma: PhantomData,
            }
            .behind_a_handle()
        }

        fn check_forms<K: NodeValue + Copy + PartialEq + std::fmt::Debug>(value: K) {
            check(record::<chroma::Sync, NoInputs, NoOutputs, NoBody<K>, NotKeyed>(value), value);
            check(record::<chroma::Sync, NoInputs, NamedOutputs, NoBody<K>, KeyAndCapturedInputs>(value), value);
            check(record::<chroma::Async, NoInputs, NoOutputs, AsyncBlock<K>, NotKeyed>(value), value);
            check(record::<chroma::Async, NoInputs, NamedOutputs, AsyncBlock<K>, KeyAndCapturedInputs>(value), value);
            check(record::<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<K>, NotKeyed>(value), value);
            check(
                record::<chroma::Sync, InputEdges, NamedOutputs, BodyAndValue<K>, KeyAndCapturedInputs>(value),
                value,
            );
            check(record::<chroma::Async, InputEdges, NoOutputs, BodyAndValue<K>, NotKeyed>(value), value);
        }

        check_forms::<u8>(3);
        check_forms::<u64>(u64::MAX);
        check_forms::<[u32; 5]>([1, 2, 3, 4, 5]);
        check_forms::<Aligned>(Aligned([9; 64]));
    }

    /// Prints each form's record and its parts, for the layout stage's supporting figures:
    /// `cargo test -p lithia-core --lib record_sizes -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints sizes; asserts nothing"]
    fn record_sizes() {
        use crate::engine::graph::scheduling::{CreatorState, RunSchedule, SchedulingState};
        let arc: usize = 2 * size_of::<usize>();
        println!(
            "plain source {} (+{arc})",
            size_of::<Node<chroma::Sync, NoInputs, NoOutputs, NoBody<u64>, NotKeyed>>()
        );
        println!(
            "async source {} (+{arc})",
            size_of::<Node<chroma::Async, NoInputs, NoOutputs, AsyncBlock<u64>, NotKeyed>>()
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
        println!("AsyncBlock<u64> {}", size_of::<AsyncBlock<u64>>());
        println!("Identity {}", size_of::<Identity>());
        println!("VisibleState {}", size_of::<VisibleState>());
        println!("Scheduling {}", size_of::<Scheduling>());
        println!("Lifetime {}", size_of::<Lifetime>());
        println!("Diagnostics {}", size_of::<Diagnostics>());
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
            size_of::<Node<chroma::Async, NoInputs, NoOutputs, AsyncBlock<u64>, NotKeyed>>(),
            size_of::<Node<chroma::Async, NoInputs, NoOutputs, AsyncBlock<Big>, NotKeyed>>()
        );
        assert_eq!(
            size_of::<Node<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<u64>, NotKeyed>>(),
            size_of::<Node<chroma::Sync, InputEdges, NoOutputs, BodyAndValue<Big>, NotKeyed>>()
        );
    }
}
