// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A minimal executor and harness for loom models of the engine (spec §11.4 step 8).
//! Compiled only under `--cfg lithia_loom`; runs are polled on loom threads instead of tokio.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Wake, Waker};

use crate::engine::context::{self, BatchTarget, Frame};
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::scope::Scope;
use crate::{Readable, engine::protocol};

type Task = Pin<Box<dyn Future<Output = ()> + Send>>;
/// Identifies a task while it lives, for its waker.
type TaskId = u64;

/// Tasks by state: ready to poll, parked until woken, or woken while being polled.
#[derive(Default)]
struct Exec {
    ready: VecDeque<(TaskId, Task)>,
    parked: BTreeMap<TaskId, Task>,
    woken: BTreeSet<TaskId>,
    polling: usize,
    next: TaskId,
    /// Whether the runtime was shut down.
    shut_down: bool,
}

loom::lazy_static! {
    /// The executor's state, as a loom object so the model sees every hand-off between threads.
    static ref EXEC: crate::engine::sync::Mutex<Exec> = crate::engine::sync::Mutex::new(Exec::default());

    /// The scopes this execution made, whose nodes [`assert_all_freed`] counts at its end.
    static ref SCOPES: crate::engine::sync::Mutex<Vec<Arc<Scope>>> = crate::engine::sync::Mutex::new(Vec::new());
}

/// Batches and engine operations under way on any thread, which may still wake parked tasks. Plain
/// atomics: bookkeeping for the stall check, not state whose interleavings the model explores.
#[allow(clippy::disallowed_types)]
static BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Notes work under way that may wake a task: a batch, or an engine operation.
pub(crate) fn busy() {
    BUSY.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Notes the end of work [`busy`] noted.
pub(crate) fn idle() {
    BUSY.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
}

/// Wakes one task: a parked task becomes ready, one being polled is polled again.
struct TaskWaker(TaskId);

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let mut exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
        match exec.parked.remove(&self.0) {
            Some(task) => exec.ready.push_back((self.0, task)),
            None => {
                exec.woken.insert(self.0);
            }
        }
    }
}

/// Queues a run or a deferred task, or drops it unpolled once the runtime was shut down.
pub(crate) fn spawn(task: Task) {
    let mut exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
    if exec.shut_down {
        drop(exec);
        return drop(task);
    }
    let id: TaskId = exec.next;
    exec.next += 1;
    exec.ready.push_back((id, task));
}

/// Shuts the runtime down as dropping tokio's does: each task is dropped where it waits, and one being polled as that
/// poll ends (spec §11.3).
pub fn shut_down() {
    let waiting: (VecDeque<(TaskId, Task)>, BTreeMap<TaskId, Task>) = {
        let mut exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
        exec.shut_down = true;
        (std::mem::take(&mut exec.ready), std::mem::take(&mut exec.parked))
    };
    drop(waiting);
}

/// Clears the executor; loom resets it per execution, so this only guards against misuse.
pub fn reset() {
    let stale: Exec = std::mem::take(&mut *EXEC.lock());
    drop(stale);
    BUSY.store(0, std::sync::atomic::Ordering::SeqCst);
}

/// Fails the model if a node outlives its execution, once what its last handles woke has been polled: nodes that support
/// themselves are never freed (spec §10.1), and an async body suspended after an emit holds its node until it is stopped.
#[cfg(feature = "test-util")]
pub fn assert_all_freed() {
    while run_one() {}
    let scopes: Vec<Arc<Scope>> = std::mem::take(&mut *SCOPES.lock());
    let live: usize = scopes.iter().map(|scope: &Arc<Scope>| scope.live()).sum();
    assert_eq!(live, 0, "lithia model: nodes outlive the execution that made them");
}

/// Polls one ready task with a waker of its own; returns whether there was one. A pending task is
/// parked until woken, so a lost wakeup leaves it parked and the model fails.
pub fn run_one() -> bool {
    let next: Option<(TaskId, Task)> = {
        let mut exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
        let next: Option<(TaskId, Task)> = exec.ready.pop_front();
        if next.is_some() {
            exec.polling += 1;
        }
        next
    };
    let Some((id, mut task)) = next else {
        return false;
    };
    let waker: Waker = Waker::from(Arc::new(TaskWaker(id)));
    let mut cx: Context<'_> = Context::from_waker(&waker);
    let pending: bool = task.as_mut().poll(&mut cx).is_pending();
    let mut exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
    exec.polling -= 1;
    if pending && !exec.shut_down {
        if exec.woken.remove(&id) {
            exec.ready.push_back((id, task));
        } else {
            exec.parked.insert(id, task);
        }
    } else {
        exec.woken.remove(&id);
        drop(exec);
        drop(task);
    }
    true
}

/// Nothing ready and nothing being polled: a task another thread polls may still drop what it holds.
fn queue_empty() -> bool {
    let exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
    exec.ready.is_empty() && exec.polling == 0
}

/// Whether no thread can make progress: nothing ready or being polled, no batch under way, and a
/// task parked. Waiting threads count how often they find it so, and fail the model past a bound.
fn stalled() -> bool {
    let exec: crate::engine::sync::MutexGuard<'_, Exec> = EXEC.lock();
    exec.ready.is_empty()
        && exec.polling == 0
        && !exec.parked.is_empty()
        && BUSY.load(std::sync::atomic::Ordering::SeqCst) == 0
}

/// Idle spins with every task parked after which a waiting thread fails the model.
const STALL_SPINS: u32 = 16;

/// Counts a waiting thread's idle spins; panics once every task has stayed parked too long.
fn note_idle(spins: &mut u32, unsettled: bool) {
    if unsettled && stalled() {
        *spins += 1;
        assert!(
            *spins < STALL_SPINS,
            "lithia model: every task is parked while the scope is unsettled (a lost wakeup)"
        );
    } else {
        *spins = 0;
    }
}

/// A scope the model's batches are delivered in, like one `#[lithia::test]` task.
#[derive(Clone)]
pub struct ModelScope(Arc<Scope>);

impl ModelScope {
    /// A fresh scope.
    pub fn new() -> ModelScope {
        let scope: Arc<Scope> = Scope::new();
        SCOPES.lock().push(scope.clone());
        ModelScope(scope)
    }

    /// Runs `f` as one poll of a lithia task in this scope: its writes form one batch.
    pub fn batch<R>(&self, f: impl FnOnce() -> R) -> R {
        busy();
        let frame: Frame = Frame::new(BatchTarget::Scope(self.0.clone()));
        let result: R = context::entered(&frame, f);
        protocol::deliver::deliver_outside(frame.take_batch(), &self.0);
        idle();
        result
    }

    /// Runs `f` as one poll of a lithia task that then awaits `flush()`: the writer runs what its
    /// batch readies on this thread, one run a poll (spec §11.4, step 4), then queued work until settled.
    pub fn flush_batch<R>(&self, f: impl FnOnce() -> R) -> R {
        busy();
        let frame: Frame = Frame::new(BatchTarget::Scope(self.0.clone()));
        let result: R = context::entered(&frame, f);
        let mut cx: Context<'_> = Context::from_waker(Waker::noop());
        let mut writer: crate::engine::exec::fast_path::FlushWriter =
            crate::engine::exec::fast_path::FlushWriter::new(frame.take_batch(), self.0.clone());
        while context::entered(&frame, || Pin::new(&mut writer).poll(&mut cx)).is_pending() {}
        drop(writer);
        idle();
        self.flush();
        result
    }

    /// Whether every propagation window of the scope has settled.
    pub fn settled(&self) -> bool {
        self.0.is_settled()
    }

    /// Live nodes created in this scope: each node's lifecycle, as the model sees it.
    #[cfg(feature = "test-util")]
    pub fn live(&self) -> usize {
        self.0.live()
    }

    /// Runs queued work on this thread until the scope has settled, like `flush()`.
    pub fn flush(&self) {
        let mut spins: u32 = 0;
        loop {
            if run_one() {
                spins = 0;
                continue;
            }
            if self.settled() && queue_empty() {
                return;
            }
            note_idle(&mut spins, !self.settled());
            loom::thread::yield_now();
        }
    }
}

impl Default for ModelScope {
    fn default() -> Self {
        ModelScope::new()
    }
}

/// Runs queued work until `stop` is set; the body of a model worker thread.
pub fn work_until(stop: &loom::sync::atomic::AtomicBool) {
    loop {
        if run_one() {
            continue;
        }
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        loom::thread::yield_now();
    }
}

/// The strong reference a run task has to its node while it polls, dropped by the thread that ends the run. The engine's
/// `Arc`s are std's, so a model has it apart for loom to try every place of its drop.
pub struct TaskReference(#[allow(dead_code)] NodeRef);

/// A run task's reference to `node`, which anchors nothing (spec §10.1).
pub fn task_reference<N: Readable>(node: &N) -> TaskReference {
    TaskReference(node.__lithia_node().node)
}

/// Whether `node` and its descendants hold no open entry, no run, queued or in flight, and no unframed
/// write on its way; waves first, then nodes parents first, so each lock sees the run that idled it.
pub fn quiet<N: Readable>(node: &N) -> bool {
    let root: NodeRef = node.__lithia_node().node;
    let mut closure: BTreeMap<NodeId, NodeRef> = BTreeMap::new();
    let mut stack: Vec<NodeRef> = vec![root];
    while let Some(node) = stack.pop() {
        let id: NodeId = node.identity().id;
        if closure.contains_key(&id) {
            continue;
        }
        stack.extend(node.scheduling().lock().children());
        closure.insert(id, node);
    }
    // A settled wave synchronizes with nothing a word's reader loads, so the nodes' locks come after.
    !closure.values().any(crate::engine::graph::chain::wave_under_way)
        && closure.values().all(|node: &NodeRef| node.scheduling().lock().is_quiet() && !node.awaits_any_load())
}

impl ModelScope {
    /// Runs queued work until the scope has settled and `node`'s subtree is quiet, like
    /// `lithia::testing::settled`: it also waits for suspended runs to end.
    pub fn settle<N: Readable>(&self, node: &N) {
        let mut spins: u32 = 0;
        loop {
            if run_one() {
                spins = 0;
                continue;
            }
            if self.settled() && queue_empty() && quiet(node) {
                return;
            }
            note_idle(&mut spins, true);
            loom::thread::yield_now();
        }
    }
}

/// A node's flicker suppression, for models of stabilizations racing its phase's changes and its readers (spec §7.6,
/// §11.4 step 1).
pub struct FlickerModel(NodeRef);

impl FlickerModel {
    /// The protocol of `node`, a node no run or write changes meanwhile.
    pub fn of<N: Readable>(node: &N) -> FlickerModel {
        FlickerModel(node.__lithia_node().node)
    }

    /// Fails the node with a new failure, as a panicking run does.
    pub fn fail(&self) {
        self.0.visible_state().fail(crate::Failure::new("model", *self.0.identity().site));
    }

    /// Ends a run with an item or a write's success: leaves `Pending` and `Failed`, and clears the error.
    pub fn succeed(&self) {
        use crate::engine::graph::visible_state::phase;
        self.0.visible_state().succeed(phase::PENDING | phase::FAILED);
    }

    /// Enters `Pending` for a starting run and leaves `Failed`; the error stays.
    pub fn begin_run(&self) {
        self.0.visible_state().begin_run();
    }

    /// Lets a suspended run's `Pending` be stabilized, if it is still pending.
    pub fn show_pending(&self) {
        self.0.visible_state().show_pending();
    }

    /// Stabilizes what the node holds; the stamp the stabilization took, or 0 if it changed nothing.
    pub fn stabilize(&self) -> u64 {
        crate::engine::graph::ids::Bits::to_bits(self.0.stabilize())
    }

    /// The stabilized state and error, which its readers see.
    pub fn stabilized(&self) -> (crate::State, Option<Arc<crate::Failure>>) {
        (self.0.visible_state().state(), self.0.visible_state().stabilized_error())
    }

    /// The state and error a stabilization would stabilize now; panics while a run's `Pending` passes, which no node at
    /// rest may be left in.
    pub fn held(&self) -> (crate::State, Option<Arc<crate::Failure>>) {
        let held: Option<(crate::State, Option<Arc<crate::Failure>>)> =
            self.0.visible_state().current_state_and_error(self.0.identity().shape.disposed.0);
        held.expect("a passing `Pending` holds no state")
    }

    /// The newest stamp the state or the error stamp took, or 0.
    pub fn stabilized_stamp(&self) -> u64 {
        crate::engine::graph::ids::Bits::to_bits(self.0.visible_state().stamps.stabilized_stamp())
    }
}

/// A word cell, as a node's value of a word type holds it, for models of its orderings (spec §11.4 step 5).
pub struct WordModel(crate::engine::sync::WordCell);

impl WordModel {
    /// A cell holding `word`, or empty, as an output is before its first emit.
    pub fn new(word: Option<u64>) -> WordModel {
        WordModel(crate::engine::sync::WordCell::new(word))
    }

    /// The word, or none while the cell is empty.
    pub fn load(&self) -> Option<u64> {
        self.0.load()
    }

    /// Stores `word`, calling `then` before any reader can see it, as a commit takes its stamp.
    pub fn store_then(&self, word: u64, then: impl FnOnce()) {
        self.0.store_then(Some(word), then);
    }
}
