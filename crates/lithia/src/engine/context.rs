// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where lithia is running on this thread: frames, batches and scopes (spec §6.2, §11.3).

use std::cell::{Cell, RefCell, RefMut};
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::{Arc, Weak};

use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::epoch::{Epoch, Scope, ScopeToken};
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::run::RunControl;

/// A function deferred until an epoch settles.
pub(crate) struct Deferred {
    pub(crate) f: Box<dyn FnOnce() + Send>,
    /// Held until the function has run, or until it is dropped unrun.
    pub(crate) token: ScopeToken,
    pub(crate) runtime: Option<tokio::runtime::Handle>,
}

/// Nodes a batch wrote, each with the stamp it took and the sub-nodes it changed; one is held inline, so
/// a write from outside lithia, a batch of its own, allocates nothing for it.
pub(crate) type Changed = smallvec::SmallVec<[(WeakNodeRef, NodeId, Stamp, SubNodeSet); 1]>;

/// Writes, node creations, reflows and deferrals made between two batch boundaries.
#[derive(Default)]
pub(crate) struct Batch {
    /// Written source nodes, the stamp each write took and the sub-nodes it changed.
    pub(crate) writes: Changed,
    /// Reflow targets and the stamp each reflow took.
    pub(crate) reflows: Vec<(WeakNodeRef, NodeId, Stamp)>,
    /// New derived and async source nodes.
    pub(crate) creations: Vec<WeakNodeRef>,
    /// Surviving children of a disposed node, which rerun.
    pub(crate) reruns: Vec<WeakNodeRef>,
    /// Reclaimed keyed nodes whose captures changed, which rerun.
    pub(crate) refreshes: Vec<WeakNodeRef>,
    pub(crate) defers: Vec<Deferred>,
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.writes.is_empty()
            && self.reflows.is_empty()
            && self.creations.is_empty()
            && self.reruns.is_empty()
            && self.refreshes.is_empty()
            && self.defers.is_empty()
    }
}

/// Whom a frame's batch is delivered for.
#[derive(Clone)]
pub(crate) enum Target {
    /// An outside batch in this scope: a lithia task, or blocking work it started.
    Scope(Arc<Scope>),
    /// A node's run, polled or doing blocking work: child epochs while in flight, an outside batch after.
    Run(Arc<RunControl>),
}

/// One batch being collected.
pub(crate) struct Frame {
    pub(crate) target: Target,
    /// Made at the first record: most frames record nothing, and then build and drop no batch.
    batch: RefCell<Option<Batch>>,
}

impl Frame {
    pub(crate) fn new(target: Target) -> Frame {
        Frame { target, batch: RefCell::new(None) }
    }

    /// The run this frame collects for, once done with the frame; `None` for a scope's.
    pub(crate) fn into_run(self) -> Option<Arc<RunControl>> {
        match self.target {
            Target::Run(run) => Some(run),
            Target::Scope(_) => None,
        }
    }

    pub(crate) fn take_batch(&self) -> Batch {
        self.batch.borrow_mut().take().unwrap_or_default()
    }

    /// Takes the batch, if anything was recorded; unlike `take_batch`, builds none otherwise.
    pub(crate) fn take_recorded(&self) -> Option<Batch> {
        let mut batch: RefMut<'_, Option<Batch>> = self.batch.borrow_mut();
        // Tested first, so a frame that recorded nothing moves no batch out.
        if batch.is_none() {
            return None;
        }
        batch.take()
    }

    /// The batch being collected, made if nothing was recorded yet.
    fn batch_mut(&self) -> RefMut<'_, Batch> {
        RefMut::map(self.batch.borrow_mut(), |batch: &mut Option<Batch>| batch.get_or_insert_with(Batch::default))
    }

    pub(crate) fn scope(&self) -> Arc<Scope> {
        match &self.target {
            Target::Scope(scope) => scope.clone(),
            Target::Run(run) => run.scope(),
        }
    }
}

/// A plain tokio task and the scope its writes go to.
type TaskScope = (tokio::task::Id, Weak<Scope>);
/// The scope of each plain task that wrote, by task id, and the size at which gone ones are pruned next.
struct TaskScopes {
    map: BTreeMap<tokio::task::Id, Weak<Scope>>,
    prune_at: usize,
}
/// The scope this thread's writes go to outside any task.
type ThreadScope = Option<Arc<Scope>>;

/// Where this thread stands: the frame current on it, and how many closures that may not write it is inside. Neither
/// drops, so both outlive every other thread-local; a write or a creation reads them in one lookup (spec §6.1, §6.2).
struct ThreadState {
    frame: Cell<*const Frame>,
    closure_depth: Cell<u32>,
}

/// A copy of where this thread stands, borrowed for one call.
#[derive(Clone, Copy)]
pub(crate) struct Here<'a> {
    pub(crate) frame: Option<&'a Frame>,
    pub(crate) closure_depth: u32,
}

impl Here<'_> {
    /// The run this frame belongs to, if it is a run's.
    fn run(&self) -> Option<&Arc<RunControl>> {
        match self.frame.map(|frame: &Frame| &frame.target) {
            Some(Target::Run(run)) => Some(run),
            _ => None,
        }
    }
}

crate::engine::sync::thread_local! {
    static THREAD: ThreadState =
        const { ThreadState { frame: Cell::new(std::ptr::null()), closure_depth: Cell::new(0) } };
    static CLOSURE_CREATIONS: RefCell<Vec<WeakNodeRef>> = const { RefCell::new(Vec::new()) };
    static THREAD_SCOPE: RefCell<ThreadScope> = const { RefCell::new(None) };
    /// The task whose scope this thread looked up last, so its repeated writes skip `TASK_SCOPES`.
    static LAST_TASK: RefCell<Option<TaskScope>> = const { RefCell::new(None) };
}

/// Runs `f` with `frame` current on this thread; the previous frame is current again once `f`
/// returns or unwinds. `let n: u32 = context::entered(&frame, || 1);`
pub(crate) fn entered<R>(frame: &Frame, f: impl FnOnce() -> R) -> R {
    enter(frame, f)
}

/// Runs `f` with no frame current, as between two tasks; the previous frame is current again once
/// `f` returns or unwinds. `let n: u32 = context::unframed(|| 1);`
pub(crate) fn unframed<R>(f: impl FnOnce() -> R) -> R {
    enter(std::ptr::null(), f)
}

fn enter<R>(frame: *const Frame, f: impl FnOnce() -> R) -> R {
    /// Restores the previous frame; private to this call, so it is never leaked or reordered.
    struct Restore {
        previous: *const Frame,
        entered: *const Frame,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = THREAD.try_with(|state: &ThreadState| {
                debug_assert!(std::ptr::eq(state.frame.get(), self.entered), "lithia: frames left out of order");
                state.frame.set(self.previous);
            });
        }
    }
    let previous: *const Frame = THREAD.with(|state: &ThreadState| state.frame.replace(frame));
    let _restore: Restore = Restore { previous, entered: frame };
    f()
}

/// Calls `f` with the current frame, if any.
pub(crate) fn with_frame<R>(f: impl FnOnce(Option<&Frame>) -> R) -> R {
    with_here(|here: Here<'_>| f(here.frame))
}

/// Calls `f` with where this thread stands, read in one lookup.
#[allow(unsafe_code)]
pub(crate) fn with_here<R>(f: impl FnOnce(Here<'_>) -> R) -> R {
    let (pointer, closure_depth): (*const Frame, u32) = THREAD
        .try_with(|state: &ThreadState| (state.frame.get(), state.closure_depth.get()))
        .unwrap_or((std::ptr::null(), 0));
    // SAFETY: a non-null pointer was set by `entered`, which outlives its borrow of the frame and
    // restores the previous pointer on return or unwind; its guard is private to it, so it can be
    // neither leaked nor dropped out of order, and the pointer belongs to this thread alone.
    let frame: Option<&Frame> = unsafe { pointer.as_ref() };
    f(Here { frame, closure_depth })
}

/// The run that creates here: the one being polled, or the one whose blocking work this is.
pub(crate) fn creating_run() -> Option<Arc<RunControl>> {
    with_here(|here: Here<'_>| here.run().cloned())
}

/// The run that creates here, if any, and the scope a creation joins, read in one lookup (spec §11.3).
pub(crate) fn creation() -> (Option<Arc<RunControl>>, Arc<Scope>) {
    with_here(|here: Here<'_>| match here.frame {
        Some(frame) => (here.run().cloned(), frame.scope()),
        None => (None, detached_scope()),
    })
}

/// The scope of the current task or thread (spec §11.3).
pub(crate) fn current_scope() -> Arc<Scope> {
    with_frame(|frame: Option<&Frame>| match frame {
        Some(frame) => frame.scope(),
        None => detached_scope(),
    })
}

/// The scope of a task or thread lithia did not start.
pub(crate) fn detached_scope() -> Arc<Scope> {
    if let Some(id) = tokio::task::try_id() {
        return task_scope(id);
    }
    THREAD_SCOPE
        .try_with(|slot: &RefCell<ThreadScope>| slot.borrow_mut().get_or_insert_with(Scope::new).clone())
        .unwrap_or_else(|_| Scope::new())
}

/// Scopes of tasks lithia did not start, by task id.
#[allow(clippy::disallowed_types)] // loom models run no tokio tasks
static TASK_SCOPES: parking_lot::Mutex<TaskScopes> =
    parking_lot::Mutex::new(TaskScopes { map: BTreeMap::new(), prune_at: 64 });

fn task_scope(id: tokio::task::Id) -> Arc<Scope> {
    // A live cached scope is the one the map holds: an entry is replaced only once its scope is gone.
    let cached: Option<Arc<Scope>> = LAST_TASK
        .try_with(|last: &RefCell<Option<TaskScope>>| {
            last.borrow()
                .as_ref()
                .filter(|(known, _): &&(tokio::task::Id, Weak<Scope>)| *known == id)
                .and_then(|(_, weak): &(tokio::task::Id, Weak<Scope>)| weak.upgrade())
        })
        .ok()
        .flatten();
    if let Some(scope) = cached {
        return scope;
    }
    let scope: Arc<Scope> = {
        let mut scopes: parking_lot::MutexGuard<'_, TaskScopes> = TASK_SCOPES.lock();
        match scopes.map.get(&id).and_then(Weak::upgrade) {
            Some(scope) => scope,
            None => {
                // Pruned when the map has doubled since, so many live tasks prune in amortized O(1).
                if scopes.map.len() >= scopes.prune_at {
                    scopes.map.retain(|_, weak: &mut Weak<Scope>| weak.strong_count() > 0);
                    scopes.prune_at = (scopes.map.len() * 2).max(64);
                }
                // Open epochs hold their scope, so a flush finds it while work remains; once the
                // scope is gone there is nothing left to wait for, and a fresh one is equivalent.
                let scope: Arc<Scope> = Scope::new();
                scopes.map.insert(id, Arc::downgrade(&scope));
                scope
            }
        }
    };
    let _ = LAST_TASK.try_with(|last: &RefCell<Option<TaskScope>>| {
        *last.borrow_mut() = Some((id, Arc::downgrade(&scope)));
    });
    scope
}

/// Marks the current thread as running a user closure that may not write (spec §6.1); counts on
/// this thread, so it is not `Send`.
pub(crate) struct ClosureGuard(PhantomData<*const ()>);

impl ClosureGuard {
    pub(crate) fn enter() -> ClosureGuard {
        THREAD.with(|state: &ThreadState| state.closure_depth.set(state.closure_depth.get() + 1));
        ClosureGuard(PhantomData)
    }
}

impl Drop for ClosureGuard {
    fn drop(&mut self) {
        THREAD.with(|state: &ThreadState| state.closure_depth.set(state.closure_depth.get() - 1));
    }
}

fn closure_depth() -> u32 {
    THREAD.try_with(|state: &ThreadState| state.closure_depth.get()).unwrap_or(0)
}

/// Whether this thread is running an `update`, `modify`, `equals` or read closure.
pub(crate) fn in_closure() -> bool {
    closure_depth() > 0
}

/// Panics if called inside an `update`, `modify` or `equals` closure.
#[track_caller]
pub(crate) fn assert_not_in_closure(operation: &str) {
    refuse_in_closure(closure_depth(), operation);
}

#[track_caller]
fn refuse_in_closure(depth: u32, operation: &str) {
    if depth > 0 {
        panic!(
            "lithia: {operation} inside an update, modify or equals closure is not allowed; \
             it could deadlock against another thread's write lock"
        );
    }
}

/// Starts a write to `node` here: panics inside an `update`, `modify` or `equals` closure, and returns whether the
/// running body's writes to it are left alone, a cut writer's rerun (spec §6.1, §7.4); one lookup for both.
#[track_caller]
pub(crate) fn begin_write(node: NodeId, operation: &str) -> bool {
    // The panic is raised out here, where it is reported at the caller's call site.
    let (depth, suppressed): (u32, bool) = with_here(|here: Here<'_>| {
        (here.closure_depth, here.run().is_some_and(|run: &Arc<RunControl>| run.suppresses(node)))
    });
    refuse_in_closure(depth, operation);
    suppressed
}

/// Delivers node creations made inside a closure, and runs the drops it gathered, once the write lock is released.
pub(crate) struct ClosureCreations(());

impl ClosureCreations {
    pub(crate) fn new() -> ClosureCreations {
        ClosureCreations(())
    }
}

impl Drop for ClosureCreations {
    fn drop(&mut self) {
        if closure_depth() != 0 {
            return;
        }
        // The drops the closure gathered (spec §10.3).
        crate::engine::lifetime::drops::run_gathered();
        let creations: Vec<WeakNodeRef> = CLOSURE_CREATIONS
            .try_with(|list: &RefCell<Vec<WeakNodeRef>>| std::mem::take(&mut *list.borrow_mut()))
            .unwrap_or_default();
        if !creations.is_empty() {
            let batch: Batch = Batch { creations, ..Batch::default() };
            crate::engine::protocol::deliver_outside(batch, &detached_scope());
        }
    }
}

/// Records a change to a source node, and the sub-nodes it changed, in the current batch, or delivers it at once.
pub(crate) fn record_write(node: &NodeRef, stamp: Stamp, sub_nodes: SubNodeSet) {
    let write: (WeakNodeRef, NodeId, Stamp, SubNodeSet) = (Arc::downgrade(node), node.header().id, stamp, sub_nodes);
    let detached: Option<Batch> = with_here(|here: Here<'_>| {
        note_written(here, node);
        record_in(here.frame, |batch: &mut Batch| batch.writes.push(write))
    });
    deliver_detached(detached);
}

/// Notes, on the running node, a node it writes without an edge, so `lithia::test::settled`
/// follows the write (spec §11.3).
fn note_written(here: Here<'_>, node: &NodeRef) {
    let Some(writer) = here.run().and_then(|run: &Arc<RunControl>| run.node.upgrade()) else {
        return;
    };
    let header: &crate::engine::graph::node::Header = writer.header();
    let target: *const () = Arc::as_ptr(node).cast::<()>();
    let edge: bool = std::ptr::eq(Arc::as_ptr(&writer).cast::<()>(), target)
        || header.targets.iter().any(|weak: &WeakNodeRef| std::ptr::eq(weak.as_ptr().cast::<()>(), target));
    if edge {
        return;
    }
    crate::testing::trace::note_wrote(&mut header.lock_sched().trace, node);
}

/// Whether the running body's writes to `node` are left alone: a cut writer's rerun (spec §7.4).
pub(crate) fn suppressed(node: NodeId) -> bool {
    with_here(|here: Here<'_>| here.run().is_some_and(|run: &Arc<RunControl>| run.suppresses(node)))
}

/// Records a reclaimed keyed node that reruns on new captures (spec §10.1, Keyed nodes).
pub(crate) fn record_refresh(node: &NodeRef) {
    let weak: WeakNodeRef = Arc::downgrade(node);
    record(move |batch: &mut Batch| batch.refreshes.push(weak));
}

/// Records a reflow in the current batch, or delivers it at once.
pub(crate) fn record_reflow(node: &NodeRef, stamp: Stamp) {
    let detached: Option<Batch> = with_here(|here: Here<'_>| {
        note_written(here, node);
        record_in(here.frame, |batch: &mut Batch| batch.reflows.push((Arc::downgrade(node), node.header().id, stamp)))
    });
    deliver_detached(detached);
}

/// Records a new derived or async source node, which gets its first run at delivery.
pub(crate) fn record_creation(node: &NodeRef) {
    let weak: WeakNodeRef = Arc::downgrade(node);
    let detached: Option<Batch> = with_here(move |here: Here<'_>| {
        if here.frame.is_none() && here.closure_depth > 0 {
            CLOSURE_CREATIONS.with(|list: &RefCell<Vec<WeakNodeRef>>| list.borrow_mut().push(weak));
            return None;
        }
        record_in(here.frame, move |batch: &mut Batch| batch.creations.push(weak))
    });
    deliver_detached(detached);
}

/// Records surviving children of a disposed node, which rerun.
pub(crate) fn record_reruns(nodes: Vec<WeakNodeRef>) {
    if nodes.is_empty() {
        return;
    }
    record(move |batch: &mut Batch| batch.reruns.extend(nodes));
}

/// Records a deferred function in the current batch, or attaches it to the latest epoch.
pub(crate) fn record_defer(deferred: Deferred) {
    let pending: Option<Deferred> = with_frame(move |frame: Option<&Frame>| match frame {
        Some(frame) => {
            frame.batch_mut().defers.push(deferred);
            None
        }
        None => Some(deferred),
    });
    if let Some(deferred) = pending {
        let epoch: Option<Arc<Epoch>> = deferred.token.scope().last();
        match epoch {
            Some(epoch) => crate::engine::protocol::attach_defers(vec![epoch], vec![deferred]),
            None => crate::engine::protocol::fire_deferred(deferred),
        }
    }
}

fn record(push: impl FnOnce(&mut Batch)) {
    let detached: Option<Batch> = with_frame(move |frame: Option<&Frame>| record_in(frame, push));
    deliver_detached(detached);
}

/// Pushes into `frame`'s batch, or into a batch of its own, returned for delivery, when there is no frame.
fn record_in(frame: Option<&Frame>, push: impl FnOnce(&mut Batch)) -> Option<Batch> {
    match frame {
        Some(frame) => {
            push(&mut frame.batch_mut());
            None
        }
        None => {
            let mut batch: Batch = Batch::default();
            push(&mut batch);
            Some(batch)
        }
    }
}

/// Delivers a batch recorded with no frame, as an outside batch of this task's or thread's scope.
fn deliver_detached(detached: Option<Batch>) {
    if let Some(batch) = detached {
        crate::engine::protocol::deliver_outside(batch, &detached_scope());
    }
}
