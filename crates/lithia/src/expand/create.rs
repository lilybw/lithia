// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Node creation, called by `node!` expansions (spec §4.5, §11.4 step 7).

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::{ArcCell, AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Mutex, MutexGuard};
use tokio::runtime::Handle;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::handle::{DerivedNode, NodeHandle, SourceNode};
use crate::api::options::{Equals, Options, PickEquals};
use crate::api::site::SiteKey;
use crate::engine::context;
use crate::engine::diag::DiagState;
use crate::engine::graph::header::{ChainRoot, Header, KeyedState, Kind, Lifetime, phase};
use crate::engine::graph::ids::{self, Atomic, NodeId, RunId, Stamp, WriterId};
use crate::engine::graph::keyed::{Inputs, Key, ParentRead, ReadMasks, read_masks, same_reads, same_targets};
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{Body, BodySlot, BoxFut, Code, Node, NodeRef, Parents, TypedNodeRef};
use crate::engine::graph::outputs::Outputs;
use crate::engine::graph::sched::{Sched, SchedGuard};
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sub_nodes::{Read, Reads, SubNodeStamps, SubNodes};
use crate::engine::lifetime::handles::{HandleCount, SharedLease};
use crate::engine::protocol::batch;
use crate::engine::protocol::reclaim::{decided, keep_lineage, refresh, unclaim};
use crate::engine::run::{RunControl, Yielder};
use crate::expand::capture::Captured;
use crate::expand::keyed::{self, Keyed};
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

#[allow(clippy::too_many_arguments)]
pub(super) fn new_node<K: NodeValue>(
    site: &'static Site,
    kind: Kind,
    deps: &[NodeHandle],
    captured: &Captured,
    value: K,
    body: BodySlot<K>,
    mut options: Options<K>,
    outputs: crate::engine::graph::outputs::Outputs,
) -> TypedNodeRef<K> {
    // Sorted and distinct, borrowed from `deps`, which hold them for the whole call; the header clones them once.
    let mut parents: smallvec::SmallVec<[&NodeRef; 4]> = deps.iter().map(|dep: &NodeHandle| &dep.0).collect();
    parents.sort_by_key(|p: &&NodeRef| p.header().id);
    parents.dedup_by_key(|p: &mut &NodeRef| p.header().id);
    let parent_ids: Box<[NodeId]> = parents.iter().map(|p: &&NodeRef| p.header().id).collect();
    let masks: ReadMasks<'_> = read_masks(&parent_ids, deps, options.reads.as_deref());
    let (key, inputs): (Option<Key>, Option<Inputs>) = match options.keyed.take() {
        None => (None, None),
        Some(mut keyed) => {
            if let Some(reclaimed) = keyed.reclaimed.take() {
                let node: TypedNodeRef<K> = keyed::typed(reclaimed);
                // The lookup compared what the dependencies read; masks a crate gave either node are compared here
                // (spec §7.6, Access).
                let given: bool = node.header.keyed.reads_given || options.reads.is_some();
                if same_targets(&node.header, &captured.0) && (!given || same_reads(&node.header, &masks)) {
                    let (key, inputs): (Key, Inputs) = keyed.key(site);
                    refresh(&node, value, body, inputs, options.equals, captured.2.clone());
                    keep_lineage(&node.header);
                    decided(&node);
                    // The node keeps the key it was created with; this copy may carry user drop glue.
                    crate::engine::lifetime::drops::drop_later(key, node.header.runtime.as_ref());
                    return node;
                }
                // Its body would write other nodes now, or read other sub-nodes of a parent: a new node takes the key.
                let erased: NodeRef = node;
                unclaim(&erased);
            }
            let (key, inputs): (Key, Inputs) = Keyed::key(keyed, site);
            (Some(key), Some(inputs))
        }
    };
    // A plain source whose values, comparator and key never drop off the protocol never uses its
    // runtime, so it takes no share of the handle's count, which every thread on the runtime changes.
    let needs_runtime: bool = kind != Kind::Source
        || !outputs.is_empty()
        || key.is_some()
        || !crate::engine::lifetime::drops::drops_inline::<K>()
        || options.equals.as_ref().is_some_and(Equals::owns_data);
    let runtime: Option<Handle> = if needs_runtime { runtime_for(kind, site) } else { None };
    let sync_body: bool = matches!(body, Some(Body::Sync(_)));
    let reads: Reads = masks
        .into_iter()
        .map(|read: ParentRead<'_>| -> Option<Read> {
            read.map(|(mask, versions): (SubNodeSet, &Arc<SubNodeStamps>)| Read { mask, versions: versions.clone() })
        })
        .collect();
    // A host-node has a change stamp for its own value and one per output, any other node one for its value, and
    // every node its state and error stamps (spec §7.6).
    let value_count: Option<u8> = if outputs.is_empty() {
        options.sub_nodes
    } else {
        Some(crate::engine::graph::outputs::value_count(outputs.len()))
    };
    let starts_pending: bool = kind != Kind::Source;
    let stamps: Arc<SubNodeStamps> = match value_count {
        Some(count) => SubNodeStamps::new(count, starts_pending),
        None => SubNodeStamps::plain(starts_pending),
    };
    let sub_nodes: Option<Box<SubNodes>> = SubNodes::boxed(reads, outputs);
    let owned: Parents = parents.iter().map(|p: &&NodeRef| (*p).clone()).collect();
    let chain_root: ChainRoot = ChainRoot::of(&owned, options.shape.whole_batches());
    let (run, scope): (Option<Arc<RunControl>>, Arc<Scope>) = context::creation();
    let creator: Option<NodeId> = run.as_ref().and_then(|r: &Arc<RunControl>| r.node_id);
    let pending: bool = kind != Kind::Source;
    let mut targets: Vec<NodeRef> = Vec::new();
    for node in &captured.0 {
        if !targets.iter().any(|known: &NodeRef| known.header().id == node.header().id) {
            targets.push(node.clone());
        }
    }
    let creator_node: Option<NodeRef> = run.as_ref().and_then(|r: &Arc<RunControl>| r.node.upgrade());
    let id: NodeId = ids::next_node_id();
    // A node created in a run writes under the lineage its creation shares with the same creation
    // in the creator's next run: by its key, or else its place among the site's creations (spec §7.4).
    let lineage: Option<Arc<Lineage>> = match (&run, &creator_node) {
        (Some(run), Some(creator)) => {
            let at: SiteKey = std::ptr::from_ref(site).addr();
            let (from, place): (Arc<Lineage>, u64) =
                run.creation(at, key.is_some(), || creator.header().lineage_root());
            Some(match &key {
                Some(key) => from.keyed(at, key),
                None => from.nth(at, place),
            })
        }
        _ => None,
    };
    let writer: WriterId = lineage.as_ref().map_or(WriterId::node(id), |lineage: &Arc<Lineage>| lineage.id);
    let closed: bool = creator_node.as_ref().is_some_and(|c: &NodeRef| c.header().lock_sched().closed);
    let held: bool = creator_node.is_some() && !closed;
    let top_level: bool = run.is_none();
    let supportable: bool = top_level && !parents.is_empty() && kind != Kind::Source;
    let warn_first_run: bool = kind != Kind::Source && (top_level || (!held && !closed));
    scope.live.fetch_add(1, Ordering::SeqCst);
    let node: TypedNodeRef<K> = Arc::new(Node {
        header: Header {
            id,
            site,
            creator,
            kind,
            is_unit: Node::<K>::is_unit(),
            value_type: std::any::TypeId::of::<K>(),
            shape: options.shape,
            version: Atomic::new(Stamp::NONE),
            stamps,
            sub_nodes,
            phase: AtomicU32::new(if pending { phase::PENDING | phase::SHOWN_PENDING } else { 0 }),
            error: ArcCell::new(None),
            runs: Atomic::new(if kind == Kind::AsyncSource { RunId::FIRST } else { RunId::NONE }),
            block_run: Atomic::new(if kind == Kind::AsyncSource { RunId::FIRST } else { RunId::NONE }),
            write: Mutex::new(()),
            sched: Mutex::new(Sched::new(kind != Kind::Source)),
            parents: Mutex::new(Some(owned)),
            parent_ids,
            targets: targets.iter().map(Arc::downgrade).collect(),
            writer,
            lineage,
            runtime,
            sync_body,
            heavy: Default::default(),
            scope,
            changes: Mutex::new(None),
            streamed: AtomicBool::new(false),
            lifetime: Lifetime {
                counted: AtomicBool::new(true),
                anchors: AtomicUsize::new(1),
                captured: AtomicUsize::new(0),
                support: Mutex::new(None),
                edges: AtomicU64::new(0),
                blocked: AtomicU64::new(0),
                // Its handle anchors it until `node!` returns.
                flags: AtomicU32::new(crate::engine::lifetime::support::flags::LIVE),
                trial: Mutex::new(None),
                scoped: AtomicBool::new(false),
                supportable,
                held_by: Mutex::new(None),
                writers: Mutex::new(Vec::new()),
                lease: Mutex::new(if kind == Kind::AsyncSource { captured.2.clone() } else { None }),
            },
            keyed: KeyedState {
                key,
                inputs: Mutex::new(inputs),
                undecided: AtomicBool::new(false),
                reads_given: options.reads.is_some(),
            },
            diag: DiagState::new(warn_first_run),
            chain_root,
        },
        value: crate::engine::word::ValueCell::new(Some(value)),
        code: Mutex::new(Code { body, equals: options.equals }),
    });
    let erased: NodeRef = node.clone();
    // A new child of ghosts is linked as disposal leaves a surviving one; with only ghosts for
    // parents, it is disposed as disposal would have (spec §10.5).
    let orphan: bool = !parents.is_empty() && protocol::link(&erased, &parents);
    let keyed: bool = erased.header().keyed.key.is_some();
    if keyed && top_level {
        crate::engine::diag::key_outside_run(site);
    }
    if let Some(creator) = creator_node.as_ref() {
        let mut guard: SchedGuard<'_> = creator.header().lock_sched();
        if !guard.closed {
            *erased.header().lifetime.held_by.lock() = Some(Arc::downgrade(creator));
            crate::engine::lifetime::support::edges::joined(erased.header(), creator.header());
        }
        let alike: Vec<NodeRef> = guard.note_created(&erased, keyed);
        drop(guard);
        if crate::engine::graph::keyed::is_duplicate(&erased, &alike) {
            crate::engine::diag::duplicate_key(site);
        }
        drop(alike);
        progress::bump();
    }
    drop(creator_node);
    if supportable {
        // Teardown takes support's reference under this lock once the node is a ghost, so a node
        // disposed of while it is created is let go before its creation returns (spec §10.5).
        let mut slot: MutexGuard<'_, Option<NodeRef>> = erased.header().lifetime.support.lock();
        let held: bool = !erased.header().is_ghost();
        if held {
            *slot = Some(erased.clone());
        }
        drop(slot);
        if held {
            crate::engine::diag::support_held(site);
        }
    }
    // Once the node is held, so that its writer edges find it supported.
    if !targets.is_empty() {
        crate::engine::lifetime::support::edges::add_writer(&erased, &targets);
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

/// A source node with a new outside handle; generic over its value only, so every `node!` shares it.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn source_node<K: NodeValue>(
    site: &'static Site,
    kind: Kind,
    captured: &Captured,
    value: K,
    body: BodySlot<K>,
    options: Options<K>,
    implicit: PickEquals<K>,
    outputs: Outputs,
) -> SourceNode<K> {
    let place: crate::engine::graph::place::Place<K> = crate::engine::graph::place::Place::Node(new_node(
        site,
        kind,
        &[],
        captured,
        value,
        body,
        options.or_implicit(implicit),
        outputs,
    ));
    SourceNode {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::Leaf::new(place, HandleCount::new(false)),
        },
    }
}

/// A derived node with a new outside handle; generic over its value only, so every `node!` shares it.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn derived_node<K: NodeValue>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: Body<K>,
    options: Options<K>,
    implicit: PickEquals<K>,
    outputs: Outputs,
) -> DerivedNode<K> {
    let place: crate::engine::graph::place::Place<K> = crate::engine::graph::place::Place::Node(new_node(
        site,
        Kind::Derived,
        deps,
        captured,
        init,
        Some(body),
        options.or_implicit(implicit),
        outputs,
    ));
    DerivedNode {
        node: crate::api::handle::node_of::NodeOf {
            inner: crate::api::handle::node_of::Leaf::new(place, HandleCount::new(false)),
        },
    }
}

/// Creates a source node holding `value` (spec §3.1).
#[doc(hidden)]
pub fn source<K: NodeValue>(
    site: &'static Site,
    value: K,
    options: Options<K>,
    implicit: PickEquals<K>,
) -> SourceNode<K> {
    source_node(site, Kind::Source, &Captured::default(), value, None, options, implicit, Box::new([]))
}

/// A source node whose body may write `targets`, for the tests of support's counts.
#[cfg(test)]
pub(crate) fn source_writing(site: &'static Site, targets: &[NodeRef]) -> SourceNode<u32> {
    let mut captured: Captured = Captured::default();
    captured.0.extend(targets.iter().cloned());
    source_node(
        site,
        Kind::Source,
        &captured,
        0,
        None,
        Options::new(crate::api::options::Shape::new()),
        |_| None,
        Box::new([]),
    )
}

/// Creates a source node fed by an async block, pending with `init` until its first item (spec §8).
#[doc(hidden)]
#[inline]
pub fn source_async<K, F>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: F,
    options: Options<K>,
    implicit: PickEquals<K>,
) -> SourceNode<K>
where
    K: NodeValue,
    F: Future<Output = K> + Send + 'static,
{
    let body: Body<K> = Body::Once(leased(captured, block));
    source_node(site, Kind::AsyncSource, captured, init, Some(body), options, implicit, Box::new([]))
}

/// Creates a source node fed by an async block that yields (spec §3.6).
#[doc(hidden)]
#[inline]
pub fn source_gen<K, G, F>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    block: G,
    options: Options<K>,
    implicit: PickEquals<K>,
) -> SourceNode<K>
where
    K: NodeValue,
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
    source_node(site, Kind::AsyncSource, captured, init, Some(body), options, implicit, Box::new([]))
}

/// Creates a derived node with a synchronous body (spec §3.1).
#[doc(hidden)]
#[inline]
pub fn derived<K, B>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K>,
    implicit: PickEquals<K>,
) -> DerivedNode<K>
where
    K: NodeValue,
    B: Fn() -> K + Send + Sync + 'static,
{
    let body: Body<K> = Body::Sync(Arc::new(body));
    derived_node(site, deps, captured, init, body, options, implicit, Box::new([]))
}

/// Creates a derived node with an async body (spec §8).
#[doc(hidden)]
#[inline]
pub fn derived_async<K, B, F>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K>,
    implicit: PickEquals<K>,
) -> DerivedNode<K>
where
    K: NodeValue,
    B: Fn() -> F + Send + Sync + 'static,
    F: Future<Output = K> + Send + 'static,
{
    let body: Body<K> = Body::Async(Arc::new(move || -> BoxFut<K> { Box::pin(body()) }));
    derived_node(site, deps, captured, init, body, options, implicit, Box::new([]))
}

/// Creates a derived node with a generator body (spec §3.6).
#[doc(hidden)]
#[inline]
pub fn derived_gen<K, B, F>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: B,
    options: Options<K>,
    implicit: PickEquals<K>,
) -> DerivedNode<K>
where
    K: NodeValue,
    B: Fn(Yielder<K>) -> F + Send + Sync + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    let body: Body<K> = Body::Gen(Arc::new(move |yielder: Yielder<K>| -> BoxFut<()> { Box::pin(body(yielder)) }));
    derived_node(site, deps, captured, init, body, options, implicit, Box::new([]))
}
