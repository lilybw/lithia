// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Node creation, called by `node!` expansions (spec §4.5, §11.4 step 7).

use std::future::Future;
use std::sync::Arc;

use tokio::runtime::Handle;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::handle::{DerivedNode, NodeHandle, SourceNode};
use crate::api::options::{Equals, KeyGiven, KeyOption, Options};
use crate::api::site::SiteKey;
use crate::engine::context;
use crate::engine::graph::header::{ChainRoot, CreatedInRun, Header, HeaderInit, HeaderRecord, KeyedIdentity, Kind};
use crate::engine::graph::ids::{self, Atomic, NodeId, RunId, WriterId};
use crate::engine::graph::keyed::{
    Inputs, Key as KeyValue, ParentRead, ReadMasks, is_duplicate, read_masks, same_reads, same_targets,
};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{
    Body, BodySlot, BoxFut, NodeRef, Parents, TypedNode, TypedNodeRef, WeakNodeRef, is_unit,
};
use crate::engine::graph::outputs::Outputs;
use crate::engine::graph::parts::{
    AsyncBlock, AsyncDerivedRecord, AsyncSourceRecord, KindTail, ParentEdges, PlainSourceRecord, SyncDerivedRecord,
    WriteTargets,
};
use crate::engine::graph::sched::{RunSchedule, SchedGuard, SchedRecord};
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sub_nodes::{Read, Reads, SubNodeRecord, SubNodeStamps};
use crate::engine::lifetime::handles::{HandleCount, SharedLease};
use crate::engine::lifetime::support;
use crate::engine::protocol::batch;
use crate::engine::protocol::reclaim::{decided, keep_lineage, refresh, unclaim};
use crate::engine::run::control::RunControl;
use crate::engine::run::yielder::Yielder;
use crate::engine::sync::{Mutex, MutexGuard};
use crate::expand::capture::Captured;
use crate::expand::keyed::{self, Keyed};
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

fn runtime_for(kind: Kind, site: &Site) -> Option<Handle> {
    // Loom models run every task on their own executor.
    if cfg!(lithia_loom) {
        return None;
    }
    match Handle::try_current() {
        Ok(handle) => Some(handle),
        Err(_) if kind == Kind::Source => None,
        Err(_) => panic!(
            "lithia: a derived node or an async source block needs a tokio runtime, \
             as tokio::spawn does ({site})"
        ),
    }
}

/// Creates a node, or hands a keyed creation the node it reclaimed: its header and record, its edges to its parents,
/// creator and targets, and its first run, recorded for delivery (spec §4.5, §11.4 step 7).
#[allow(clippy::too_many_arguments)]
pub(super) fn new_node<K: NodeValue, R: AssembledRecord<K, IdentityPart = Key::IdentityPart>, Key: KeyOption>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    value: K,
    body: BodySlot<K>,
    options: Options<K, Key>,
    outputs: Outputs,
) -> TypedNodeRef<K> {
    let kind: Kind = R::kind();
    let parents: smallvec::SmallVec<[&NodeRef; 4]> = sorted_parents(deps);
    let parent_ids: Box<[NodeId]> = parents.iter().map(|p: &&NodeRef| p.header().id).collect();
    let masks: ReadMasks<'_> = read_masks(&parent_ids, deps, options.reads.as_deref());
    let (key, inputs): (Option<KeyValue>, Option<Inputs>) = match options.keyed.into_given() {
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
            let (key, inputs): (KeyValue, Inputs) = Keyed::key(keyed, site);
            (Some(key), Some(inputs))
        }
    };
    let runtime: Option<Handle> = if needs_runtime(kind, &outputs, key.is_some(), options.equals.as_ref()) {
        runtime_for(kind, site)
    } else {
        None
    };
    let (stamps, sub_nodes): (Arc<SubNodeStamps>, Option<Box<SubNodeRecord>>) =
        stamps_of(kind, masks, outputs, options.sub_nodes);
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
    let supportable: bool = top_level && !parents.is_empty() && kind != Kind::Source;
    let warn_first_run: bool = kind != Kind::Source && (top_level || (!held && !closed));
    scope.node_created();
    let created: Option<Box<CreatedInRun>> = keeps_creation(run.is_some()).then(|| {
        Box::new(CreatedInRun {
            creator,
            lineage,
            held_by: Mutex::new(None),
            undecided: crate::engine::sync::AtomicBool::new(false),
        })
    });
    let keyed: Option<KeyedIdentity> = key.map(|key: KeyValue| KeyedIdentity {
        key: Some(key),
        inputs: Mutex::new(inputs),
        reads_given: options.reads.is_some(),
        value_type: std::any::TypeId::of::<K>(),
    });
    let init: HeaderInit = HeaderInit {
        id,
        site,
        kind,
        is_unit: is_unit::<K>(),
        shape: options.shape,
        stamps,
        sub_nodes,
        writer,
        runtime,
        scope,
        // Its handle anchors it until `node!` returns.
        flags: support::flags::LIVE,
        supportable,
        warn_first_run,
        created,
    };
    let made: PartsMadeOf<K> = PartsMadeOf {
        value,
        body,
        equals: options.equals,
        parents: ParentEdges { parents: Mutex::new(Some(owned)), parent_ids, chain_root },
        targets: targets.iter().map(Arc::downgrade).collect(),
        lease: captured.2.clone(),
        keyed,
    };
    let node: TypedNodeRef<K> = R::assemble(init, made);
    let erased: NodeRef = node.clone();
    // A new child of ghosts is linked as disposal leaves a surviving one; with only ghosts for
    // parents, it is disposed as disposal would have (spec §10.5).
    let orphan: bool = !parents.is_empty() && protocol::link::link(&erased, &parents);
    let keyed: bool = erased.header().keyed_identity().is_some();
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
    if kind != Kind::Source {
        batch::record_creation(&erased);
    }
    if orphan {
        crate::engine::lifetime::dispose::dispose_unchecked(&erased);
    }
    node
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
}

/// A record `new_node` makes: any `Node`, whose parts say what created it (spec §4.5, §5).
/// `let node: TypedNodeRef<u32> = SyncDerivedRecord::<u32>::assemble(init, made);`
pub(crate) trait AssembledRecord<K: NodeValue>: TypedNode<K> + Sized {
    /// Its keyed identity's part, which the type of its creation's options decides.
    type IdentityPart;
    /// What created the node: an async source block, a derived node, or a source.
    fn kind() -> Kind;
    /// The record made of `init` and `made`, behind its handle's pointer.
    fn assemble(init: HeaderInit, made: PartsMadeOf<K>) -> TypedNodeRef<K>;
}

crate::engine::graph::parts::impl_for_every_record!(impl AssembledRecord<K> {
    type IdentityPart = Keyed;

    #[inline]
    fn kind() -> Kind {
        if Block::is_present() {
            Kind::AsyncSource
        } else if Run::is_present() {
            Kind::Derived
        } else {
            Kind::Source
        }
    }

    #[inline]
    fn assemble(init: HeaderInit, made: PartsMadeOf<K>) -> TypedNodeRef<K> {
        let PartsMadeOf { value, body, equals, parents, targets, lease, keyed }: PartsMadeOf<K> = made;
        let parts: KindTail<Parents, Run, FastPathHint, Writes, Block, Keyed> = KindTail {
            parents: Parents::made(|| parents),
            fast_path_hint: FastPathHint::made(Default::default),
            writes: Writes::made(|| WriteTargets(targets)),
            block: Block::made(|| AsyncBlock { block_run: Atomic::new(RunId::FIRST), lease: Mutex::new(lease) }),
            keyed: Keyed::made(|| match keyed {
                Some(identity) => identity,
                None => unreachable!("lithia: a keyed record made without its key"),
            }),
            sched: Mutex::new(SchedRecord::new(Self::kind() != Kind::Source, Run::made(RunSchedule::new))),
        };
        let node: Arc<Self> = Arc::new(crate::engine::graph::node::Node {
            typed: crate::engine::graph::node::Typed {
                value: crate::engine::word::ValueCell::new(Some(value)),
                code: Code::new(body, equals),
            },
            header: HeaderRecord::new(init, parts),
        });
        node
    }
});

#[cfg(test)]
std::thread_local! {
    /// Makes this thread's creations keep what a node created in a run keeps, for the tests of that part.
    static AS_IF_CREATED_IN_RUN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a new node keeps what a node created in a run keeps: it was, or a test asks for it.
fn keeps_creation(in_run: bool) -> bool {
    #[cfg(test)]
    if AS_IF_CREATED_IN_RUN.with(std::cell::Cell::get) {
        return true;
    }
    in_run
}

/// A plain source that keeps what a node created in a run keeps, though none created it: for the tests of a
/// generation's members, which need no runtime.
#[cfg(test)]
pub(crate) fn source_as_creation(site: &'static Site) -> SourceNode<u32> {
    AS_IF_CREATED_IN_RUN.with(|flag: &std::cell::Cell<bool>| flag.set(true));
    let node: SourceNode<u32> = source(
        site,
        0,
        Options::new(crate::api::options::Policies::new()),
        |_: crate::expand::options::DefaultComparator<u32>| None,
    );
    AS_IF_CREATED_IN_RUN.with(|flag: &std::cell::Cell<bool>| flag.set(false));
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
    keyed: Keyed,
    value: K,
    body: BodySlot<K>,
    equals: Option<Equals<K>>,
    captured: &Captured,
) {
    let (key, inputs): (KeyValue, Inputs) = keyed.key(site);
    refresh(node, value, body, inputs, equals, captured.2.clone());
    keep_lineage(node.header());
    decided(node);
    // The node keeps the key it was created with; this copy may carry user drop glue.
    crate::engine::lifetime::drops::drop_later(key, node.header().runtime.as_ref());
}

/// Whether a new node needs its runtime. A plain source whose values, comparator and key never drop off the
/// protocol never uses it, so it takes no share of the handle's count, which every thread on the runtime changes.
fn needs_runtime<K: NodeValue>(kind: Kind, outputs: &Outputs, keyed: bool, equals: Option<&Equals<K>>) -> bool {
    kind != Kind::Source
        || !outputs.is_empty()
        || keyed
        || !crate::engine::lifetime::drops::drops_inline::<K>()
        || equals.is_some_and(Equals::owns_data)
}

/// A new node's stamp record, and the box of what it reads of its parents and of its outputs (spec §7.6).
fn stamps_of(
    kind: Kind,
    masks: ReadMasks<'_>,
    outputs: Outputs,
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
    let starts_pending: bool = kind != Kind::Source;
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

/// A source node with a new outside handle; generic over its value and record only, so every `node!` shares it.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn source_node<K: NodeValue, R: AssembledRecord<K, IdentityPart = Key::IdentityPart>, Key: KeyOption>(
    site: &'static Site,
    captured: &Captured,
    value: K,
    body: BodySlot<K>,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
    outputs: Outputs,
) -> SourceNode<K> {
    let place: crate::engine::graph::place::Place<K> = crate::engine::graph::place::Place::Node(new_node::<K, R, Key>(
        site,
        &[],
        captured,
        value,
        body,
        options.or_implicit(implicit),
        outputs,
    ));
    SourceNode {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::PlainNode::new(place, HandleCount::new(false)),
        },
    }
}

/// A derived node with a new outside handle; generic over its value and record only, so every `node!` shares it.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn derived_node<K: NodeValue, R: AssembledRecord<K, IdentityPart = Key::IdentityPart>, Key: KeyOption>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: Body<K>,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
    outputs: Outputs,
) -> DerivedNode<K> {
    let place: crate::engine::graph::place::Place<K> = crate::engine::graph::place::Place::Node(new_node::<K, R, Key>(
        site,
        deps,
        captured,
        init,
        Some(body),
        options.or_implicit(implicit),
        outputs,
    ));
    DerivedNode {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::PlainNode::new(place, HandleCount::new(false)),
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
) -> SourceNode<K> {
    source_node::<K, PlainSourceRecord<K, Key::IdentityPart>, Key>(
        site,
        &Captured::default(),
        value,
        None,
        options,
        implicit,
        Box::new([]),
    )
}

/// A source node whose body may write `targets`, for the tests of support's counts.
#[cfg(test)]
pub(crate) fn source_writing(site: &'static Site, targets: &[NodeRef]) -> SourceNode<u32> {
    let mut captured: Captured = Captured::default();
    captured.0.extend(targets.iter().cloned());
    source_node::<u32, crate::engine::graph::parts::WritingSourceRecord<u32>, crate::api::options::NoKey>(
        site,
        &captured,
        0,
        None,
        Options::new(crate::api::options::Policies::new()),
        |_| None,
        Box::new([]),
    )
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
) -> SourceNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    F: Future<Output = K> + Send + 'static,
{
    let body: Body<K> = Body::Once(leased(captured, block));
    source_node::<K, AsyncSourceRecord<K, Key::IdentityPart>, Key>(
        site,
        captured,
        init,
        Some(body),
        options,
        implicit,
        Box::new([]),
    )
}

/// Creates a source node fed by an async block that yields (spec §3.6).
#[doc(hidden)]
#[inline]
pub fn source_gen<K, G, F, Key>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: G,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
) -> SourceNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    G: FnOnce(Yielder<K>) -> F + Send + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    let lease: Option<SharedLease> = captured.2.clone();
    let start: Box<dyn FnOnce(Yielder<K>) -> BoxFut<()> + Send> = Box::new(move |yielder: Yielder<K>| -> BoxFut<()> {
        match lease {
            Some(lease) => Box::pin(LeasedBlock { block: block(yielder), lease: EndsLease(lease) }),
            None => Box::pin(block(yielder)),
        }
    });
    let body: Body<K> = Body::OnceGen(start);
    source_node::<K, AsyncSourceRecord<K, Key::IdentityPart>, Key>(
        site,
        captured,
        init,
        Some(body),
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
) -> DerivedNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> K + Send + Sync + 'static,
{
    let body: Body<K> = Body::Sync(Arc::new(body));
    derived_node::<K, SyncDerivedRecord<K, Key::IdentityPart>, Key>(
        site,
        deps,
        captured,
        init,
        body,
        options,
        implicit,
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
    implicit: PickEquals<K>,
) -> DerivedNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
{
    let body: Body<K> = Body::Async(Arc::new(move || -> BoxFut<K> { Box::pin(body()) }));
    derived_node::<K, AsyncDerivedRecord<K, Key::IdentityPart>, Key>(
        site,
        deps,
        captured,
        init,
        body,
        options,
        implicit,
        Box::new([]),
    )
}

/// Creates a derived node with a generator body (spec §3.6).
#[doc(hidden)]
#[inline]
pub fn derived_gen<K, B, F, Key>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K, Key>,
    implicit: PickEquals<K>,
) -> DerivedNode<K>
where
    K: NodeValue,
    Key: KeyOption,
    B: Fn(Yielder<K>) -> F + Send + Sync + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    let body: Body<K> = Body::Gen(Arc::new(move |yielder: Yielder<K>| -> BoxFut<()> { Box::pin(body(yielder)) }));
    derived_node::<K, AsyncDerivedRecord<K, Key::IdentityPart>, Key>(
        site,
        deps,
        captured,
        init,
        body,
        options,
        implicit,
        Box::new([]),
    )
}
