// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Node creation, called by `node!` expansions (spec §4.5, §11.4 step 7).

use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use tokio::runtime::Handle;

use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{Equals, KeyGiven, KeyOption, Options};
use crate::api::site::SiteAddress;
use crate::engine::context;
use crate::engine::graph::async_block::{AsyncBlock, BlockCode, CurrentBlock};
use crate::engine::graph::chain::Chain;
use crate::engine::graph::identity::Identity;
use crate::engine::graph::ids::{self, AtomicBitsCell, NodeId, Stamp, WriterId};
use crate::engine::graph::keyed::{
    CapturedComparisonInputs as CapturedInputs, Edges, Key as KeyValue, edges_of, is_duplicate, same_targets,
};
use crate::engine::graph::lifetime::{CreatedInRun, Lifetime};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::load::ValueOnceThere;
use crate::engine::graph::node::{BodyCode, BoxFut, Node, NodeRef, Parents, TypedNodeRef, WeakNodeRef};
use crate::engine::graph::outputs::{AnyValue, OutputCells, drop_first_values};
use crate::engine::graph::parts::{
    BodyAndValue, BodyPart, ChromaPart, InputEdges, InputsPart, KeyAndCapturedInputs, NamedOutputs, NoBody, NoInputs,
    NoOutputs, OptionalPart, OutputsPart, ReplacedCode, WriteTargets, chroma,
};
use crate::engine::graph::place::ValueLocation;
use crate::engine::graph::scheduling::{Scheduling, SchedulingLockGuard};
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sub_nodes::SubNodeStamps;
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::handles::{HandleAnchoring, SharedLease};
use crate::engine::lifetime::{ending, support};
use crate::engine::protocol::batch;
use crate::engine::protocol::reclaim::{holds_creations, keep_lineage, mark_decided, refresh, unclaim};
use crate::engine::run::control::RunControl;
use crate::engine::run::load::UnstartedLoad;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::expand::capture::Captured;
use crate::expand::emitting::returned_last;
use crate::expand::keyed::{self, GivenKey};
#[cfg(test)]
use crate::expand::options::DefaultComparator;
use crate::expand::options::PickDefaultComparator;
use crate::{NodeValue, Readable, Site, engine::protocol, testing::progress};

/// Type-erased dependency of a derived node; requires `Readable`.
/// `let deps: [NodeHandle; 1] = [node_handle_of(&count)];`
#[doc(hidden)]
pub fn node_handle_of<R: Readable>(handle: &R) -> NodeHandle {
    handle.__lithia_node()
}

/// Fixes the output type of a body's future: `output::<(), _>(async { loop {} })`.
#[doc(hidden)]
pub fn output<T, F: Future<Output = T>>(future: F) -> F {
    future
}

/// Flags a dependency a `move` body is about to take as internal; works in generic code.
/// `move_dep(&count, true);`
#[doc(hidden)]
pub fn move_dep<R: Readable>(handle: &R, read_only: bool) {
    handle.__lithia_move_dep(read_only)
}

fn runtime_for(runs: bool, site: &Site) -> Option<Handle> {
    // Loom models run every task on their own executor.
    if cfg!(lithia_loom) {
        return None;
    }
    match Handle::try_current() {
        Ok(handle) => Some(handle),
        Err(_) if !runs => None,
        Err(_) => panic!(
            "lithia: a derived node or an async source block needs a tokio runtime, \
             as tokio::spawn does ({site})"
        ),
    }
}

/// Creates a node, or hands a keyed creation the node it reclaimed: its record, its edges to its parents,
/// creator and targets, and its first run, recorded for delivery (spec §4.5, §11.4 step 7).
#[allow(clippy::too_many_arguments)]
pub(super) fn new_node<K, Chroma, Inputs, Outputs, Body, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    value: K,
    code: Body::Code,
    options: Options<K, Key>,
    outputs: OutputCells,
) -> TypedNodeRef<K>
where
    K: NodeValue,
    Chroma: ChromaPart,
    Inputs: InputsPart,
    Outputs: OutputsPart,
    Body: BodyPart<Value = K>,
    Key: KeyOption,
{
    let has_body: bool = Body::HAS_BODY;
    debug_assert_eq!(
        <Outputs as OptionalPart<NamedOutputs>>::is_present(),
        !outputs.is_empty(),
        "lithia: a host-node has outputs, and no other node does"
    );
    debug_assert!(
        <Inputs as OptionalPart<InputEdges>>::is_present() || deps.is_empty(),
        "lithia: dependencies for a node without inputs"
    );
    debug_assert!(
        <Body::WriteTargets as OptionalPart<WriteTargets>>::is_present() || captured.write_targets.is_empty(),
        "lithia: write targets for a node without a body"
    );
    let parents: smallvec::SmallVec<[&NodeRef; 4]> = sorted_parents(deps);
    let edges: Edges = edges_of(deps, options.reads.as_deref());
    let (key, captures): (Option<KeyValue>, Option<CapturedInputs>) = match options.keyed.into_given() {
        None => (None, None),
        Some(KeyGiven(mut keyed)) => {
            if let Some(reclaimed) = keyed.reclaimed.take() {
                let node: TypedNodeRef<K> = keyed::typed(reclaimed);
                // Its handle is counted in first: a node that can still run then goes on.
                let _handle: DerivedHandle<K> = DerivedHandle::outside(&ValueLocation::Node(node.clone()));
                // The lookup matched its edges, so it reads what this creation would.
                if !node.as_node().runs_no_more() && same_targets(node.as_node(), &captured.write_targets) {
                    reuse::<Body>(&node, site, keyed, value, code, options.equals, &outputs);
                    return node;
                }
                // It is over, or its body would write other nodes now: a new node takes the key.
                let erased: NodeRef = node;
                unclaim(&erased);
            }
            let (key, captures): (KeyValue, CapturedInputs) = GivenKey::key(keyed, site);
            (Some(key), Some(captures))
        }
    };
    let runtime: Option<Handle> = if needs_runtime(has_body, &outputs, key.is_some(), options.equals.as_ref()) {
        runtime_for(has_body, site)
    } else {
        None
    };
    // Every node has its state and error stamps, and a node a crate gives parts their stamps too; it starts `Pending`
    // if it has a body, unless that has run already. A host-node's outputs keep their own stamps, so its parts are its outputs (spec §7.6).
    let parts: u8 = if outputs.is_empty() { options.parts.unwrap_or(0) } else { 0 };
    let pending: bool = code.begins_pending();
    let stamps: Arc<SubNodeStamps> = SubNodeStamps::new(parts, pending);
    let owned: Parents = parents.iter().map(|p: &&NodeRef| (*p).clone()).collect();
    let chain_root: Chain = Chain::of(&owned, edges.len() > 1 || options.shape.whole_batches());
    let (run, scope): (Option<Arc<RunControl>>, Arc<Scope>) = context::creation();
    let creator: Option<NodeId> = run.as_ref().and_then(|r: &Arc<RunControl>| r.node_id);
    let targets: Vec<NodeRef> = targets_of(captured);
    let creator_node: Option<NodeRef> = run.as_ref().and_then(|r: &Arc<RunControl>| r.node.upgrade());
    let id: NodeId = ids::next_node_id();
    let lineage: Option<Arc<Lineage>> = lineage_for(run.as_ref(), creator_node.as_ref(), site, key.as_ref());
    let writer: WriterId = lineage.as_ref().map_or(WriterId::node(id), |lineage: &Arc<Lineage>| lineage.id);
    let top_level: bool = run.is_none();
    let changes_itself: bool = top_level && code.changes_its_node_by_itself();
    scope.node_created();
    let created: CreatedInRun = CreatedInRun { creator, lineage, held_by: Mutex::new(None) };
    let node: TypedNodeRef<K> = Node::<Chroma, Inputs, Outputs, Body, Key::RecordPart> {
        identity: Identity { id, site, writer, scope, runtime, shape: options.shape },
        visible_state: VisibleState::new(pending, stamps),
        scheduling: Scheduling::new(has_body, Body::RUN_AT_CREATION),
        // Its handle anchors it until `node!` returns.
        lifetime: Lifetime::new(created, support::flags::SUPPORTED),
        body: Body::new(value, code, options.equals),
        inputs: OptionalPart::made(|| InputEdges {
            parents: Mutex::new(Some(owned)),
            edges: edges.into_iter().collect(),
            chain_root,
        }),
        outputs: OptionalPart::made(|| NamedOutputs { own: AtomicBitsCell::new(Stamp::NONE), cells: outputs }),
        keyed: OptionalPart::made(|| match key {
            Some(key) => KeyAndCapturedInputs {
                key: Some(key),
                captured: Mutex::new(captures),
                value_type: std::any::TypeId::of::<K>(),
            },
            None => unreachable!("lithia: a keyed record made without its key"),
        }),
        write_targets: OptionalPart::made(|| WriteTargets(targets.iter().map(Arc::downgrade).collect())),
        chroma: PhantomData,
    }
    .behind_a_handle();
    let erased: NodeRef = node.clone();
    if changes_itself {
        ending::support_until_its_block_ends(erased.lifetime());
    }
    // A child of disposed parents is linked like any other, and runs once as written (spec §10.5).
    if !parents.is_empty() {
        protocol::link::link(&erased, &parents);
    }
    let keyed: bool = erased.keyed().is_some();
    if keyed && top_level {
        crate::engine::diag::key_outside_run(site);
    }
    let maker_lives: bool =
        creator_node.as_ref().is_some_and(|creator: &NodeRef| join_creator(&erased, creator, keyed, site));
    drop(creator_node);
    if !maker_lives {
        // Made outside any run, or left behind as it is made.
        support::edges::leave_behind(&erased);
        if has_body {
            hold_by_support(&erased, site);
        }
    }
    // Once the node is held, so that its writer edges find it supported.
    if !targets.is_empty() {
        support::edges::add_writer(&erased, &targets);
    }
    drop(targets);
    if has_body {
        batch::record_creation(&erased);
    }
    node
}

/// The nodes `deps` depend on, sorted by id and distinct, borrowed from `deps`, which hold them for the whole
/// creation; the record clones them once.
fn sorted_parents(deps: &[NodeHandle]) -> smallvec::SmallVec<[&NodeRef; 4]> {
    let mut parents: smallvec::SmallVec<[&NodeRef; 4]> = deps.iter().map(|dep: &NodeHandle| &dep.node).collect();
    parents.sort_by_key(|p: &&NodeRef| p.identity().id);
    parents.dedup_by_key(|p: &mut &NodeRef| p.identity().id);
    parents
}

/// Hands a reclaimed node this creation's value, code, captures and comparators, then a rerun; it keeps its lineage
/// and the key it was created with, and its outputs their values (spec §10.1, Keyed nodes).
fn reuse<Body: BodyPart>(
    node: &TypedNodeRef<Body::Value>,
    site: &'static Site,
    keyed: GivenKey,
    value: Body::Value,
    code: Body::Code,
    equals: Option<Equals<Body::Value>>,
    outputs: &OutputCells,
) {
    let (key, captures): (KeyValue, CapturedInputs) = keyed.key(site);
    drop_first_values(outputs, node.as_node().identity().runtime());
    refresh::<Body>(node, value, code, captures, equals, outputs);
    settle_reclaimed(node, key);
}

/// Has a refreshed node keep its lineage, and lets it run again (spec §7.2, §10.1, Keyed nodes).
pub(super) fn settle_reclaimed<K: NodeValue>(node: &TypedNodeRef<K>, key: KeyValue) {
    keep_lineage(node.as_node());
    mark_decided(node);
    // The node keeps the key it was created with; this copy may carry user drop glue.
    crate::engine::lifetime::drops::drop_later(key, node.as_node().identity().runtime());
}

/// Whether a new node needs its runtime. A plain source whose values, comparator and key never drop off the
/// protocol never uses it, so it takes no share of the handle's count, which every thread on the runtime changes.
fn needs_runtime<K: NodeValue>(runs: bool, outputs: &OutputCells, keyed: bool, equals: Option<&Equals<K>>) -> bool {
    runs || !outputs.is_empty()
        || keyed
        || !crate::engine::lifetime::drops::drops_inline::<K>()
        || equals.is_some_and(Equals::owns_data)
}

/// The distinct nodes a new node's captures may write: its targets (spec §7.4).
fn targets_of(captured: &Captured) -> Vec<NodeRef> {
    let mut targets: Vec<NodeRef> = Vec::new();
    for node in &captured.write_targets {
        if !targets.iter().any(|known: &NodeRef| known.identity().id == node.identity().id) {
            targets.push(node.clone());
        }
    }
    targets
}

/// The lineage a node created in a run writes under, which the same creation in the creator's next run shares: by
/// its key, or else its place among the site's creations (spec §7.4).
fn lineage_for(
    run: Option<&Arc<RunControl>>,
    creator: Option<&NodeRef>,
    site: &'static Site,
    key: Option<&KeyValue>,
) -> Option<Arc<Lineage>> {
    let (run, creator): (&Arc<RunControl>, &NodeRef) = (run?, creator?);
    let at: SiteAddress = std::ptr::from_ref(site).addr();
    let (from, place): (Arc<Lineage>, u64) = run.creation(at, key.is_some(), || creator.lineage_root());
    Some(match key {
        Some(key) => from.keyed(at, key),
        None => from.nth(at, place),
    })
}

/// Joins a node its creator's run created to the run's generation, or its keyed set, under the creator's lock, with
/// its creation edge unless the creator holds no creations of it any more; a key the run created twice is reported (spec
/// §7.2, §10.1). False if the creator has ended.
fn join_creator(node: &NodeRef, creator: &NodeRef, keyed: bool, site: &'static Site) -> bool {
    let mut guard: SchedulingLockGuard<'_> = creator.scheduling().lock();
    let held: bool = holds_creations(creator.as_node(), &guard);
    if held {
        let _: Option<WeakNodeRef> = node.lifetime().hold_in(Some(Arc::downgrade(creator)));
        support::edges::count_creation_edge(node.lifetime(), creator.lifetime());
    }
    let alike: Vec<NodeRef> = guard.note_created(node, keyed, held);
    let has_ended: bool = guard.disposed;
    drop(guard);
    if is_duplicate(node, &alike) {
        crate::engine::diag::duplicate_key(site);
    }
    drop(alike);
    progress::bump();
    !has_ended
}

/// Lets support hold a node with a body that no maker holds, unless it was disposed while it was created (spec §10.1).
fn hold_by_support(node: &NodeRef, site: &'static Site) {
    // Teardown takes support's reference under this lock once the node is a ghost, so a node
    // disposed of while it is created is let go before its creation returns (spec §10.5).
    let mut slot: MutexGuard<'_, Option<NodeRef>> = node.lifetime().support.lock();
    let held: bool = !node.visible_state().is_ghost();
    if held {
        *slot = Some(node.clone());
    }
    drop(slot);
    if held {
        crate::engine::diag::support_held(site);
    }
}

/// The async `block`, which emits, as its source node runs it, ending the lease of the handles it took over when it ends (spec §4.2, §8).
pub(super) fn block_of<K, F>(captured: &Captured, block: F) -> CurrentBlock<K>
where
    K: NodeValue,
    F: Future<Output = Option<K>> + Send + 'static,
{
    CurrentBlock::brought(BlockCode::Async(leased(captured, block)), captured.lease.clone())
}

/// `block`, which ends the lease of the handles it took over once it drops (spec §4.2).
fn leased<T, F: Future<Output = T> + Send + 'static>(captured: &Captured, block: F) -> BoxFut<T> {
    match captured.lease.clone() {
        Some(lease) => Box::pin(LeasedBlock { block, lease: EndsLease(lease) }),
        None => Box::pin(block),
    }
}

pin_project_lite::pin_project! {
    /// A one-shot block that ends its lease once dropped: fields drop in order, so the lease ends
    /// after what the block still owns (spec §4.2).
    struct LeasedBlock<F> {
        #[pin]
        block: F,
        lease: EndsLease,
    }
}

impl<F: Future> Future for LeasedBlock<F> {
    type Output = F::Output;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<F::Output> {
        self.project().block.poll(cx)
    }
}

/// Ends a lease when dropped.
struct EndsLease(SharedLease);

impl Drop for EndsLease {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// A source node with a new outside handle; generic over its value and parts only, so every `node!` shares it.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn source_node<K, Chroma, Outputs, Body, Key>(
    site: &'static Site,
    captured: &Captured,
    value: K,
    code: Body::Code,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: OutputCells,
) -> SourceHandle<K>
where
    K: NodeValue,
    Chroma: ChromaPart,
    Outputs: OutputsPart,
    Body: BodyPart<Value = K>,
    Key: KeyOption,
{
    let node: TypedNodeRef<K> = new_node::<K, Chroma, NoInputs, Outputs, Body, Key>(
        site,
        &[],
        captured,
        value,
        code,
        options.or_implicit(default_comparator),
        outputs,
    );
    SourceHandle {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::PlainNode::new(
                crate::engine::graph::place::ValueLocation::Node(node),
                HandleAnchoring::new(false),
            ),
        },
    }
}

/// A derived node with a new outside handle; generic over its value and parts only, so every `node!` shares it.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn derived_node<K, Chroma, Outputs, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    code: BodyCode<K>,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: OutputCells,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Chroma: ChromaPart,
    Outputs: OutputsPart,
    Key: KeyOption,
{
    let node: TypedNodeRef<K> = new_node::<K, Chroma, InputEdges, Outputs, BodyAndValue<K>, Key>(
        site,
        deps,
        captured,
        init,
        Some(code),
        options.or_implicit(default_comparator),
        outputs,
    );
    DerivedHandle {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::PlainNode::new(
                crate::engine::graph::place::ValueLocation::Node(node),
                HandleAnchoring::new(false),
            ),
        },
    }
}

/// Creates a source node holding `value` (spec §3.1).
#[doc(hidden)]
pub fn source<K: NodeValue, Key: KeyOption>(
    site: &'static Site,
    value: K,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
) -> SourceHandle<K> {
    source_node::<K, chroma::Sync, NoOutputs, NoBody<K>, Key>(
        site,
        &Captured::default(),
        value,
        (),
        options,
        default_comparator,
        Box::new([]),
    )
}

/// A node with a body but no code and no inputs, which no `node!` form makes and which needs no runtime, whose body
/// may write `targets`: for the tests of the run protocol and of support's counts.
#[cfg(test)]
pub(crate) fn node_with_body_and_no_code(
    site: &'static Site,
    targets: &[NodeRef],
    shape: crate::api::options::Policies,
) -> SourceHandle<u32> {
    // A node with a body takes a runtime as it is made: one that lives as long as the tests do, and runs nothing.
    #[allow(clippy::disallowed_types, reason = "no model of loom's reaches this fixture")]
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Builder::new_current_thread().build().expect("a runtime"));
    let _entered: tokio::runtime::EnterGuard<'_> = RUNTIME.enter();
    let mut captured: Captured = Captured::default();
    captured.write_targets.extend(targets.iter().cloned());
    // Made in a frame whose batch is dropped, so its creation is never delivered: it has no code to run.
    let frame: crate::engine::context::Frame =
        crate::engine::context::Frame::new(crate::engine::context::BatchTarget::Scope(Scope::new()));
    let node: SourceHandle<u32> = context::entered(&frame, || {
        source_node::<u32, chroma::Sync, NoOutputs, BodyAndValue<u32>, crate::api::options::NoKey>(
            site,
            &captured,
            0,
            None,
            Options::new(shape),
            |_: DefaultComparator<u32>| None,
            Box::new([]),
        )
    });
    drop(frame.take_recorded());
    // As if its first run had ended: seeded, and its value its first item.
    node.node.as_node().visible_state().phase.store(0, std::sync::atomic::Ordering::SeqCst);
    node.node.as_node().scheduling().lock().creation_undelivered = false;
    node
}

/// Creates a source node that awaits `value`, a future or an async block that emits nothing, pending with `init` until
/// then: its run hands `value` over, as `emit { node: value }` would (spec §3.1, §3.6, §8).
#[doc(hidden)]
#[inline]
pub fn source_async<K, F, Key>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    value: F,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
) -> SourceHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    F: Future<Output = K> + Send + 'static,
{
    let value: ValueOnceThere = leased(captured, async move { Some(Arc::new(value.await) as AnyValue) });
    let load: UnstartedLoad = UnstartedLoad::of_a_new_node(site, value);
    source_node::<K, chroma::Async, NoOutputs, AsyncBlock<K>, Key>(
        site,
        captured,
        init,
        CurrentBlock::brought(BlockCode::HandsOver(vec![load]), captured.lease.clone()),
        options,
        default_comparator,
        Box::new([]),
    )
}

/// Creates a derived node with a synchronous body (spec §3.1).
#[doc(hidden)]
#[inline]
pub fn derived<K, B, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> K + Send + Sync + 'static,
{
    let code: BodyCode<K> = BodyCode::Sync { call: Arc::new(move || -> Option<K> { Some(body()) }), emits: false };
    derived_node::<K, chroma::Sync, NoOutputs, Key>(
        site,
        deps,
        captured,
        init,
        code,
        options,
        default_comparator,
        Box::new([]),
    )
}

/// Creates a derived node with an async body (spec §8).
#[doc(hidden)]
#[inline]
pub fn derived_async<K, B, F, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
{
    let code: BodyCode<K> = BodyCode::Async {
        future: Arc::new(move || -> BoxFut<Option<K>> { Box::pin(returned_last(body())) }),
        emits: false,
    };
    derived_node::<K, chroma::Async, NoOutputs, Key>(
        site,
        deps,
        captured,
        init,
        code,
        options,
        default_comparator,
        Box::new([]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_source_that_drops_inline_goes_without_its_runtime() {
        let none: OutputCells = Box::new([]);
        assert!(!needs_runtime::<u32>(false, &none, false, None));
        assert!(!needs_runtime::<String>(false, &none, false, None));
        assert!(needs_runtime::<u32>(true, &none, false, None), "a node with a body");
        assert!(needs_runtime::<u32>(false, &none, true, None), "a keyed node");
        assert!(needs_runtime::<Vec<String>>(false, &none, false, None), "a value that may drop user code");
        let owning: Equals<u32> = {
            let owned: Vec<u32> = vec![1];
            Equals::shared(move |a: &u32, b: &u32| owned.contains(a) && a == b)
        };
        assert!(needs_runtime::<u32>(false, &none, false, Some(&owning)));
        let plain: Equals<u32> = Equals::shared(|a: &u32, b: &u32| a == b);
        assert!(!needs_runtime::<u32>(false, &none, false, Some(&plain)));
    }
}
