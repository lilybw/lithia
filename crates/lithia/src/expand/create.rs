// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Node creation, called by `node!` expansions (spec §4.5, §11.4 step 7).

use std::future::Future;
use std::sync::Arc;

use tokio::runtime::Handle;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{Equals, KeyGiven, KeyOption, Options};
use crate::api::site::SiteKey;
use crate::engine::context;
use crate::engine::graph::header::{ChainRoot, CreatedInRun, Header, HeaderInit};
use crate::engine::graph::ids::{self, NodeId, WriterId};
use crate::engine::graph::keyed::{
    Inputs as CapturedInputs, Key as KeyValue, ParentRead, ReadMasks, is_duplicate, read_masks, same_reads,
    same_targets,
};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{BodyCode, BodySlot, BoxFut, Node, NodeRef, Parents, TypedNodeRef, WeakNodeRef};
use crate::engine::graph::outputs::OutputCells;
use crate::engine::graph::parts::{
    Body, BodyPart, ChromaPart, InputsPart, NoBody, NoInputs, NoOutputs, OptionalPart, OutputsPart, PartsMadeOf, chroma,
};
use crate::engine::graph::sched::{RunSchedule, SchedGuard};
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sub_nodes::{Read, Reads, SubNodeRecord, SubNodeStamps};
use crate::engine::lifetime::handles::{HandleCount, SharedLease};
use crate::engine::lifetime::support;
use crate::engine::protocol::batch;
use crate::engine::protocol::reclaim::{decided, keep_lineage, refresh, unclaim};
use crate::engine::run::control::RunControl;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::expand::capture::Captured;
use crate::expand::keyed::{self, GivenKey};
#[cfg(test)]
use crate::expand::options::DefaultComparator;
use crate::expand::options::PickEquals;
use crate::{NodeValue, Readable, Site, engine::protocol, testing::progress};

/// Type-erased dependency of a derived node; requires `Readable`.
/// `let deps: [NodeHandle; 1] = [node_ref(&count)];`
#[doc(hidden)]
pub fn node_ref<R: Readable>(handle: &R) -> NodeHandle {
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

/// Creates a node, or hands a keyed creation the node it reclaimed: its header and record, its edges to its parents,
/// creator and targets, and its first run, recorded for delivery (spec §4.5, §11.4 step 7).
#[allow(clippy::too_many_arguments)]
pub(super) fn new_node<K, Chroma, Inputs, Outputs, Body, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    value: K,
    body: BodySlot<K>,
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
    let has_body: bool = <Body::RunState as OptionalPart<RunSchedule>>::is_present();
    debug_assert_eq!(
        <Outputs as OptionalPart<crate::engine::graph::parts::Outputs>>::is_present(),
        !outputs.is_empty(),
        "lithia: a host-node has outputs, and no other node does"
    );
    let parents: smallvec::SmallVec<[&NodeRef; 4]> = sorted_parents(deps);
    let parent_ids: Box<[NodeId]> = parents.iter().map(|p: &&NodeRef| p.header().id).collect();
    let masks: ReadMasks<'_> = read_masks(&parent_ids, deps, options.reads.as_deref());
    let (key, captures): (Option<KeyValue>, Option<CapturedInputs>) = match options.keyed.into_given() {
        None => (None, None),
        Some(KeyGiven(mut keyed)) => {
            if let Some(reclaimed) = keyed.reclaimed.take() {
                let node: TypedNodeRef<K> = keyed::typed(reclaimed);
                if reusable(node.header(), captured, &masks, options.reads.is_some()) {
                    reuse(&node, site, keyed, value, body, options.equals, captured);
                    return node;
                }
                // Its body would write other nodes now, or read other sub-nodes of a parent: a new node takes the key.
                let erased: NodeRef = node;
                unclaim(&erased);
            }
            let (key, captures): (KeyValue, CapturedInputs) = GivenKey::key(keyed, site);
            (Some(key), Some(captures))
        }
    };
    // Only code runs; a node with a body always has it, but for the tests' node that has none.
    let runs: bool = body.is_some();
    let runtime: Option<Handle> = if needs_runtime(runs, &outputs, key.is_some(), options.equals.as_ref()) {
        runtime_for(runs, site)
    } else {
        None
    };
    let (stamps, sub_nodes): (Arc<SubNodeStamps>, Option<Box<SubNodeRecord>>) =
        stamps_of(has_body, masks, outputs, options.sub_nodes);
    let owned: Parents = parents.iter().map(|p: &&NodeRef| (*p).clone()).collect();
    let chain_root: ChainRoot = ChainRoot::of(&owned, options.shape.whole_batches());
    let (run, scope): (Option<Arc<RunControl>>, Arc<Scope>) = context::creation();
    let creator: Option<NodeId> = run.as_ref().and_then(|r: &Arc<RunControl>| r.node_id);
    let targets: Vec<NodeRef> = targets_of(captured);
    let creator_node: Option<NodeRef> = run.as_ref().and_then(|r: &Arc<RunControl>| r.node.upgrade());
    let id: NodeId = ids::next_node_id();
    let lineage: Option<Arc<Lineage>> = lineage_for(run.as_ref(), creator_node.as_ref(), site, key.as_ref());
    let writer: WriterId = lineage.as_ref().map_or(WriterId::node(id), |lineage: &Arc<Lineage>| lineage.id);
    let closed: bool = creator_node.as_ref().is_some_and(|c: &NodeRef| c.header().lock_sched().closed);
    let held: bool = creator_node.is_some() && !closed;
    let top_level: bool = run.is_none();
    let supportable: bool = top_level && !parents.is_empty() && has_body;
    let warn_first_run: bool = has_body && (top_level || (!held && !closed));
    scope.node_created();
    let created: CreatedInRun = CreatedInRun { creator, lineage, held_by: Mutex::new(None) };
    let keyed: Option<crate::engine::graph::parts::Keyed> =
        key.map(|key: KeyValue| crate::engine::graph::parts::Keyed {
            key: Some(key),
            captured: Mutex::new(captures),
            reads_given: options.reads.is_some(),
            value_type: std::any::TypeId::of::<K>(),
        });
    let init: HeaderInit = HeaderInit {
        id,
        site,
        shape: options.shape,
        stamps,
        sub_nodes,
        writer,
        scope,
        runtime,
        created,
        // Its handle anchors it until `node!` returns.
        flags: support::flags::LIVE,
        supportable,
        warn_first_run,
    };
    let made: PartsMadeOf<K> = PartsMadeOf {
        value,
        body,
        equals: options.equals,
        inputs: crate::engine::graph::parts::Inputs { parents: Mutex::new(Some(owned)), parent_ids, chain_root },
        targets: targets.iter().map(Arc::downgrade).collect(),
        lease: captured.2.clone(),
        keyed,
    };
    let node: TypedNodeRef<K> = Node::<Chroma, Inputs, Outputs, Body, Key::RecordPart>::assemble(init, made);
    let erased: NodeRef = node.clone();
    // A new child of ghosts is linked as disposal leaves a surviving one; with only ghosts for
    // parents, it is disposed as disposal would have (spec §10.5).
    let orphan: bool = !parents.is_empty() && protocol::link::link(&erased, &parents);
    let keyed: bool = erased.header().keyed().is_some();
    if keyed && top_level {
        crate::engine::diag::key_outside_run(site);
    }
    if let Some(creator) = creator_node.as_ref() {
        join_creator(&erased, creator, keyed, site);
    }
    drop(creator_node);
    if supportable {
        hold_by_support(&erased, site);
    }
    // Once the node is held, so that its writer edges find it supported.
    if !targets.is_empty() {
        support::edges::add_writer(&erased, &targets);
    }
    drop(targets);
    if has_body {
        batch::record_creation(&erased);
    }
    if orphan {
        crate::engine::lifetime::dispose::dispose_unchecked(&erased);
    }
    node
}

/// The nodes `deps` depend on, sorted by id and distinct, borrowed from `deps`, which hold them for the whole
/// creation; the header clones them once.
fn sorted_parents(deps: &[NodeHandle]) -> smallvec::SmallVec<[&NodeRef; 4]> {
    let mut parents: smallvec::SmallVec<[&NodeRef; 4]> = deps.iter().map(|dep: &NodeHandle| &dep.0).collect();
    parents.sort_by_key(|p: &&NodeRef| p.header().id);
    parents.dedup_by_key(|p: &mut &NodeRef| p.header().id);
    parents
}

/// Whether a reclaimed node can take this creation: its body would write the same nodes, and where a crate names what
/// either reads of its parents, it reads the same (spec §7.6, Access; §10.1, Keyed nodes).
fn reusable(header: &Header, captured: &Captured, masks: &ReadMasks<'_>, reads_given: bool) -> bool {
    // The lookup compared what the dependencies read; masks a crate gave either node are compared here.
    let given: bool = header.reads_given() || reads_given;
    same_targets(header, &captured.0) && (!given || same_reads(header, masks))
}

/// Hands a reclaimed node this creation's value, body, captures and comparator, then a rerun; it keeps its lineage
/// and the key it was created with (spec §10.1, Keyed nodes).
fn reuse<K: NodeValue>(
    node: &TypedNodeRef<K>,
    site: &'static Site,
    keyed: GivenKey,
    value: K,
    body: BodySlot<K>,
    equals: Option<Equals<K>>,
    captured: &Captured,
) {
    let (key, captures): (KeyValue, CapturedInputs) = keyed.key(site);
    refresh(node, value, body, captures, equals, captured.2.clone());
    keep_lineage(node.header());
    decided(node);
    // The node keeps the key it was created with; this copy may carry user drop glue.
    crate::engine::lifetime::drops::drop_later(key, node.header().runtime());
}

/// Whether a new node needs its runtime. A plain source whose values, comparator and key never drop off the
/// protocol never uses it, so it takes no share of the handle's count, which every thread on the runtime changes.
fn needs_runtime<K: NodeValue>(runs: bool, outputs: &OutputCells, keyed: bool, equals: Option<&Equals<K>>) -> bool {
    runs || !outputs.is_empty()
        || keyed
        || !crate::engine::lifetime::drops::drops_inline::<K>()
        || equals.is_some_and(Equals::owns_data)
}

/// A new node's stamp record, and the box of what it reads of its parents and of its outputs (spec §7.6).
fn stamps_of(
    has_body: bool,
    masks: ReadMasks<'_>,
    outputs: OutputCells,
    sub_nodes: Option<u8>,
) -> (Arc<SubNodeStamps>, Option<Box<SubNodeRecord>>) {
    let reads: Reads = masks
        .into_iter()
        .map(|read: ParentRead<'_>| -> Option<Read> {
            read.map(|(mask, versions): (SubNodeSet, &Arc<SubNodeStamps>)| Read { mask, versions: versions.clone() })
        })
        .collect();
    // A host-node has a change stamp for its own value and one per output, any other node one per sub-node, and every
    // node its state and error stamps.
    let value_count: Option<u8> =
        if outputs.is_empty() { sub_nodes } else { Some(crate::engine::graph::outputs::value_count(outputs.len())) };
    let starts_pending: bool = has_body;
    let stamps: Arc<SubNodeStamps> = match value_count {
        Some(count) => SubNodeStamps::new(count, starts_pending),
        None => SubNodeStamps::plain(starts_pending),
    };
    (stamps, SubNodeRecord::boxed(reads, outputs))
}

/// The distinct nodes a new node's captures may write: its targets (spec §7.4).
fn targets_of(captured: &Captured) -> Vec<NodeRef> {
    let mut targets: Vec<NodeRef> = Vec::new();
    for node in &captured.0 {
        if !targets.iter().any(|known: &NodeRef| known.header().id == node.header().id) {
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
    let at: SiteKey = std::ptr::from_ref(site).addr();
    let (from, place): (Arc<Lineage>, u64) = run.creation(at, key.is_some(), || creator.header().lineage_root());
    Some(match key {
        Some(key) => from.keyed(at, key),
        None => from.nth(at, place),
    })
}

/// Joins a node its creator's run created to the run's generation, or its keyed set, under the creator's lock, with
/// its creation edge unless the creator is closed; a key the run created twice is reported (spec §7.2, §10.1).
fn join_creator(node: &NodeRef, creator: &NodeRef, keyed: bool, site: &'static Site) {
    let mut guard: SchedGuard<'_> = creator.header().lock_sched();
    if !guard.closed {
        let _: Option<WeakNodeRef> = node.header().hold_in(Some(Arc::downgrade(creator)));
        support::edges::joined(node.header(), creator.header());
    }
    let alike: Vec<NodeRef> = guard.note_created(node, keyed);
    drop(guard);
    if is_duplicate(node, &alike) {
        crate::engine::diag::duplicate_key(site);
    }
    drop(alike);
    progress::bump();
}

/// Lets support hold a top-level node with parents, unless it was disposed while it was created (spec §10.1).
fn hold_by_support(node: &NodeRef, site: &'static Site) {
    // Teardown takes support's reference under this lock once the node is a ghost, so a node
    // disposed of while it is created is let go before its creation returns (spec §10.5).
    let mut slot: MutexGuard<'_, Option<NodeRef>> = node.header().lifetime.support.lock();
    let held: bool = !node.header().is_ghost();
    if held {
        *slot = Some(node.clone());
    }
    drop(slot);
    if held {
        crate::engine::diag::support_held(site);
    }
}

/// `block` boxed, ending the lease of the handles it took over when it ends (spec §4.2).
pub(super) fn leased<K: NodeValue, F: Future<Output = K> + Send + 'static>(captured: &Captured, block: F) -> BoxFut<K> {
    match captured.2.clone() {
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
    body: BodySlot<K>,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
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
        body,
        options.or_implicit(implicit),
        outputs,
    );
    SourceHandle {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::PlainNode::new(
                crate::engine::graph::place::Place::Node(node),
                HandleCount::new(false),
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
    implicit: PickEquals<K>,
    outputs: OutputCells,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Chroma: ChromaPart,
    Outputs: OutputsPart,
    Key: KeyOption,
{
    let node: TypedNodeRef<K> = new_node::<K, Chroma, crate::engine::graph::parts::Inputs, Outputs, Body<K>, Key>(
        site,
        deps,
        captured,
        init,
        Some(code),
        options.or_implicit(implicit),
        outputs,
    );
    DerivedHandle {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::PlainNode::new(
                crate::engine::graph::place::Place::Node(node),
                HandleCount::new(false),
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
    implicit: PickEquals<K>,
) -> SourceHandle<K> {
    source_node::<K, chroma::Sync, NoOutputs, NoBody<K>, Key>(
        site,
        &Captured::default(),
        value,
        None,
        options,
        implicit,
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
    let mut captured: Captured = Captured::default();
    captured.0.extend(targets.iter().cloned());
    // Made in a frame whose batch is dropped, so its creation is never delivered: it has no code to run.
    let frame: crate::engine::context::Frame =
        crate::engine::context::Frame::new(crate::engine::context::Target::Scope(Scope::new()));
    let node: SourceHandle<u32> = context::entered(&frame, || {
        source_node::<u32, chroma::Sync, NoOutputs, Body<u32>, crate::api::options::NoKey>(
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
    let header: &Header = node.node.header();
    header.phase.store(0, std::sync::atomic::Ordering::SeqCst);
    header.lock_sched().unseeded = false;
    node
}

/// Creates a source node fed by an async block, pending with `init` until its first item (spec §8).
#[doc(hidden)]
#[inline]
pub fn source_async<K, F, Key>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: F,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
) -> SourceHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    F: Future<Output = K> + Send + 'static,
{
    let code: BodyCode<K> = BodyCode::Once(leased(captured, block));
    source_node::<K, chroma::Async, NoOutputs, Body<K>, Key>(
        site,
        captured,
        init,
        Some(code),
        options,
        implicit,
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
    implicit: PickEquals<K>,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> K + Send + Sync + 'static,
{
    let code: BodyCode<K> = BodyCode::Sync(Arc::new(body));
    derived_node::<K, chroma::Sync, NoOutputs, Key>(site, deps, captured, init, code, options, implicit, Box::new([]))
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
    implicit: PickEquals<K>,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
{
    let code: BodyCode<K> = BodyCode::Async(Arc::new(move || -> BoxFut<K> { Box::pin(body()) }));
    derived_node::<K, chroma::Async, NoOutputs, Key>(site, deps, captured, init, code, options, implicit, Box::new([]))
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
