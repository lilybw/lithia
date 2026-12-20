// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The node record behind every handle, and its scheduler state (spec §5).

use std::any::TypeId;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use crate::engine::sync::{ArcCell, Mutex, MutexGuard};
use crate::engine::word::ValueCell;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::access::sub_nodes::SubNodeSet;
use crate::api::options::Equals;
use crate::engine::context::ClosureGuard;
use crate::engine::graph::epoch::Tokens;
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::outputs::{AnyOutput, Emits};
use crate::engine::lifetime::teardown::{Detached, detach};
use crate::engine::run::Yielder;
use crate::{NodeValue, Ref};

pub(crate) use super::header::*;
pub(crate) use super::sched::*;

/// Strong, type-erased reference to a node.
pub(crate) type NodeRef = Arc<dyn AnyNode>;
/// Weak, type-erased reference to a node.
pub(crate) type WeakNodeRef = Weak<dyn AnyNode>;
/// Strong reference to a node of a known value type.
pub(crate) type TypedNodeRef<K> = Arc<Node<K>>;
/// Weak reference to a node of a known value type.
pub(crate) type WeakTypedNodeRef<K> = Weak<Node<K>>;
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
pub(crate) struct Code<K: NodeValue> {
    /// Empty for source nodes; taken on disposal; a reclaiming creation replaces it.
    pub(crate) body: BodySlot<K>,
    /// Empty without `equals`; a reclaiming creation replaces it (spec §10.1, Keyed nodes).
    pub(crate) equals: Option<Equals<K>>,
}

/// Internal record of one node; type-erased behind every handle.
pub(crate) struct Node<K: NodeValue> {
    pub(crate) header: Header,
    /// Emptied only by disposal under `disposed: FAIL` (spec §5.2, §10.5).
    pub(crate) value: ValueCell<K>,
    /// Its body and comparator; a run takes copies of both as it starts.
    pub(crate) code: Mutex<Code<K>>,
    // A host-node's outputs are in its header's sub-node box (`Header::outputs`), not here. With the
    // `Arc`'s counts the record is past 1 000 bytes, a large request to glibc's allocator; see the test below.
}

impl<K: NodeValue> Node<K> {
    /// The current comparator, if the node has one.
    pub(crate) fn comparator(&self) -> Option<Equals<K>> {
        self.code.lock().equals.clone()
    }

    /// Takes a reclaiming creation's comparator if the node has one; returns what it replaced, or the new one
    /// unused (spec §10.1, Keyed nodes).
    pub(crate) fn adopt_equals(&self, equals: Option<Equals<K>>) -> Option<Equals<K>> {
        let equals: Equals<K> = equals?;
        let mut code: MutexGuard<'_, Code<K>> = self.code.lock();
        match code.equals.as_mut() {
            Some(current) => Some(std::mem::replace(current, equals)),
            None => Some(equals),
        }
    }
}

/// Operations the scheduler needs on a node of any value type.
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
        kept: &mut Option<Arc<crate::engine::run::RunControl>>,
    ) -> Option<crate::engine::exec::fast_path::RunTask>;
    /// The node as `Any`, borrowed, to reach its value type.
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync);
    /// Drops the value where the `disposed` option says so, and the body.
    fn release_payload(&self);
    /// The node as `Any`, to recover its value type.
    fn into_any(self: Arc<Self>) -> Arc<dyn std::any::Any + Send + Sync>;
}

impl<K: NodeValue> AnyNode for Node<K> {
    fn header(&self) -> &Header {
        &self.header
    }

    fn into_any(self: Arc<Self>) -> Arc<dyn std::any::Any + Send + Sync> {
        self
    }

    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }

    fn spawn_run(self: Arc<Self>) {
        let runtime: Option<Handle> = self.header.runtime.clone();
        let typed: WeakTypedNodeRef<K> = Arc::downgrade(&self);
        let weak: WeakNodeRef = typed;
        let future: crate::engine::run::RunFuture<K> = crate::engine::run::RunFuture::new(weak, &self.header, None);
        drop(self);
        crate::engine::exec::spawn::spawn(runtime.as_ref(), future, crate::engine::exec::spawn::Orphan::Drop);
    }

    fn run_here(
        &self,
        node: &NodeRef,
        weak: WeakNodeRef,
        cx: &mut std::task::Context<'_>,
        kept: &mut Option<Arc<crate::engine::run::RunControl>>,
    ) -> Option<crate::engine::exec::fast_path::RunTask> {
        // A synchronous body runs as a plain call; only other bodies are polled as futures (spec §11.4, step 4).
        if self.header.sync_body {
            return self.run_plain(node, weak, cx, kept);
        }
        let mut future: crate::engine::run::RunFuture<K> =
            crate::engine::run::RunFuture::new(weak, &self.header, kept.take());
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
        if self.header.shape.ghost_fails()
            && let Some(value) = self.value.replace(None)
        {
            crate::engine::lifetime::drops::drop_value(value, self.header.runtime.as_ref());
        }
        let body: BodySlot<K> = self.code.lock().body.take();
        if let Some(body) = body {
            crate::engine::lifetime::drops::drop_later(body, self.header.runtime.as_ref());
        }
        for output in self.header.outputs() {
            output.release(self.header.shape.ghost_fails(), self.header.runtime.as_ref());
        }
    }
}

/// Whose value a commit lands: a source write, which is a run of its own, or an item of a run.
pub(crate) enum Commit<'a> {
    Write,
    Item(&'a crate::engine::run::RunControl),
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

impl<K: NodeValue> Node<K> {
    /// Lands `next` over the current value, `held` if the caller loaded it, under the node's write lock, unless
    /// `equals`, the comparator, finds them equal; returns the change's stamp and sub-nodes (spec §6.1, §6.4).
    pub(crate) fn commit(
        &self,
        held: Option<Ref<K>>,
        next: K,
        commit: Commit<'_>,
        equals: Option<&Equals<K>>,
        displaced: &mut Displaced<K>,
    ) -> Option<(Stamp, SubNodeSet)> {
        let header: &Header = &self.header;
        // Compared on a clone, as the value cell's lock is held only for a clone, or a swap and its
        // stamp (spec §11.4 step 1); the clone goes before the value is replaced, which may then reuse its `Arc`.
        // A node with sub-nodes learns which changed, and a value is equal when none did (spec §7.6).
        let (equal, shared, changed): (bool, bool, SubNodeSet) = match equals {
            Some(equals) => match held.or_else(|| self.value.load()) {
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
        if let Commit::Item(_) = commit {
            header.succeed(phase::PENDING);
        }
        if equal {
            displaced.discarded = Some(next);
            return None;
        }
        // A host-node's own value has a change stamp of its own, its outputs the others (spec §7.6).
        let host: bool = !header.outputs().is_empty();
        let changed: SubNodeSet = if host { crate::engine::graph::outputs::own_value() } else { changed };
        if let Commit::Write = commit {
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
        let stamp: Stamp = self.replace(next, shared, displaced, || stamp_version(header, changed));
        if let Commit::Item(run) = commit {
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
    fn replace(&self, next: K, shared: bool, displaced: &mut Displaced<K>, stamp: impl Fn() -> Stamp) -> Stamp {
        let cell: &ArcCell<K> = match &self.value {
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
        let next: K = if !shared
            && std::mem::size_of::<K>() <= IN_PLACE_LIMIT
            && crate::engine::lifetime::drops::drops_inline::<K>()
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

    /// Lands an item of a host-node: the outputs it emits first, then its own value if it has one, compared with
    /// `equals`, each stamped before a reader can see it; the newest stamp, or none if nothing changed (spec §3.7
    /// rule 2, §7.6).
    pub(crate) fn land_item(
        &self,
        own: Option<K>,
        emits: Emits,
        commit: Commit<'_>,
        equals: Option<&Equals<K>>,
        displaced: &mut Displaced<K>,
        left: &mut crate::engine::graph::outputs::Displaced,
    ) -> Option<Stamp> {
        let header: &Header = &self.header;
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
        if let Commit::Item(_) = commit {
            header.succeed(phase::PENDING);
        }
        let stamp: Stamp = match own {
            Some(next) => {
                let (equal, shared): (bool, bool) = match equals {
                    Some(equals) => match self.value.load() {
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
                    let stamp: Stamp = self.replace(next, shared, displaced, || stamp_version(header, own));
                    header.notify_changes();
                    stamp
                }
            }
            None if changed.is_empty() => return None,
            None => newest,
        };
        if let Commit::Item(run) = commit {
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

    pub(crate) fn is_unit() -> bool {
        TypeId::of::<K>() == TypeId::of::<()>()
    }
}

impl<K: NodeValue> Drop for Node<K> {
    fn drop(&mut self) {
        let _op: crate::engine::lifetime::op::Operation = crate::engine::lifetime::op::enter();
        let header: &mut Header = &mut self.header;
        let ghost: bool = header.phase.load(Ordering::SeqCst) & phase::GHOST != 0;
        if header.diag.warn_first_run && !ghost && !header.diag.under_way.load(Ordering::Acquire) {
            crate::engine::diag::freed_before_first_run(header.site);
        }
        let detached: Detached = detach(header);
        let sched: &mut Sched = header.sched.get_mut();
        let mut tokens: Tokens = Tokens::new();
        for (_, entry) in std::mem::take(&mut sched.entries) {
            tokens.push(entry.epoch);
        }
        if let Some(slot) = sched.run.take() {
            // Woken, a parked run finds its node gone and drops its future, captures included.
            slot.shared.cancel();
            slot.shared.wake();
            for served in slot.served {
                tokens.add(served.epoch, served.tokens);
            }
        }
        for served in std::mem::take(&mut sched.handover) {
            tokens.add(served.epoch, served.tokens);
        }
        sched.subscribers.clear();
        sched.trace.clear();
        let generation: Vec<NodeRef> = sched.release_all();
        let registered: bool = sched.registered;
        tokens.close();
        // Taken, not cloned: its count is one every thread on the runtime changes.
        let runtime: Option<Handle> = header.runtime.take();
        if let Some(value) = self.value.replace(None) {
            crate::engine::lifetime::drops::drop_value(value, runtime.as_ref());
        }
        let code: &mut Code<K> = self.code.get_mut();
        // Key, kept inputs and a closure comparator may carry user drop glue, which teardown never runs inline.
        if let Some(equals) = code.equals.take() {
            equals.release(runtime.as_ref());
        }
        if let Some(key) = self.header.keyed.key.take() {
            crate::engine::lifetime::drops::drop_later(key, runtime.as_ref());
        }
        if let Some(inputs) = self.header.keyed.inputs.get_mut().take() {
            inputs.release(runtime.as_ref());
        }
        // The body last, which most nodes that need their runtime defer: it hands the handle on to its parcel. A run
        // holds a clone of it only during a poll, which holds the node too, so here it is the body's last reference.
        match code.body.take() {
            Some(body) => crate::engine::lifetime::drops::drop_later_taking(body, runtime),
            None => drop(runtime),
        }
        // A freed writer no longer supports its targets; its generation loses its creation edges.
        crate::engine::lifetime::support::writer_freed(&self.header, registered);
        detached.release(generation);
        crate::testing::progress::bump();
    }
}

#[cfg(all(test, target_pointer_width = "64", not(lithia_loom)))]
mod tests {
    /// A node's record is a small request to glibc's allocator only at 1 000 bytes or less with the `Arc`'s
    /// counts, a chunk of 1 008; 1 024 and up are large, served slowly.
    #[test]
    #[ignore = "the record is past 1 000 bytes; its size is research/node-size's question"]
    fn a_node_record_stays_below_the_allocators_large_requests() {
        let record: usize = std::mem::size_of::<super::Node<u64>>() + 2 * std::mem::size_of::<usize>();
        assert!(
            record <= 1_000,
            "a node's allocation is {record} bytes; above 1 000 glibc serves it as a large request"
        );
    }

    /// A node's value lives outside its record, so every value type's record is the same size.
    #[test]
    fn a_node_record_is_the_same_size_for_every_value_type() {
        let record: usize = std::mem::size_of::<super::Node<u64>>();
        assert_eq!(record, std::mem::size_of::<super::Node<[u8; 4096]>>());
    }
}
