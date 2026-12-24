// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The fast path (spec §11.4, step 4): a run task, or a writer waiting in `flush` on its own write,
//! runs the ready synchronous runs of its runtime itself, spreading them once their measured work is worth it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scope::Scope;
use crate::engine::protocol::after_unlock::Spawns;
use crate::engine::protocol::batch::Batch;
use crate::engine::run::control::RunControl;

/// Ready synchronous runs grouped by runtime, to pack into runner tasks.
type Packs = Vec<(RuntimeKey, Vec<NodeRef>)>;

/// Most runs one task runs back to back before it hands the rest on.
const MAX_RUNS_PER_SLICE: u32 = 32;

/// How long one task runs back to back before it hands the rest on.
#[cfg(not(lithia_loom))]
const SLICE: std::time::Duration = std::time::Duration::from_micros(50);
/// Measured work a task must hold before it spreads it across workers.
#[cfg(not(lithia_loom))]
const REDISTRIBUTION_THRESHOLD: std::time::Duration = SLICE;
/// Runs between readings of the budget after the first run's.
const READ_EVERY: u32 = 4;
/// How long a run must take for its node to count as heavy: about what spreading it at once costs,
/// a spawn and a wake of another worker.
#[cfg(not(lithia_loom))]
const SLOW_RUN_THRESHOLD: std::time::Duration = std::time::Duration::from_micros(20);
/// Most runs in one runner task when a step spreads heavy runs at once.
const PACK: usize = 16;
/// Largest emptied queue of runs a closing fast path keeps for its next opening.
const QUEUE_KEPT: usize = 64;

/// Whether a node's last run timed on the fast path took `HEAVY` or more; a hint that no step of
/// the protocol reads, so loom need not see it (spec §11.4, step 4).
#[derive(Default)]
#[allow(clippy::disallowed_types)] // a scheduling hint, never protocol state
pub(crate) struct SlowRunHint(std::sync::atomic::AtomicBool);

/// Whether a node's runs proved heavy on the fast path; only a synchronous body's are timed.
fn is_heavy(header: &crate::engine::graph::header::Header) -> bool {
    header.last_run_was_slow.get()
}

impl SlowRunHint {
    fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Records a timed run, writing only a change so cheap runs leave the line clean.
    #[cfg(not(lithia_loom))]
    fn set(&self, heavy: bool) {
        if self.get() != heavy {
            self.0.store(heavy, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Who spends a fast path's budget: a run or runner task, or a writer waiting on its own write.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PrimaryFastPathAffector {
    /// `RUNS` runs or `SLICE` from the first, whichever comes first.
    #[default]
    Task,
    /// One unit of tokio's cooperative budget per run; once it is spent, the writer yields.
    Writer,
}

/// The runtime a run belongs to, as the fast path compares them.
#[cfg(not(lithia_loom))]
pub(crate) type RuntimeKey = Option<tokio::runtime::Id>;
/// Loom models run on one model executor, so every run belongs to it.
#[cfg(lithia_loom)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RuntimeKey;

/// The fast path of the task polled on this thread.
#[derive(Default)]
struct FastPathState {
    /// Whether a run or runner task, or a waiting writer, on this thread runs further runs itself.
    open: bool,
    runtime: RuntimeKey,
    /// Ready synchronous runs of this runtime its steps handed it, to run next here.
    next: VecDeque<WeakNodeRef>,
    /// Token closes of the runs run here, closed together when the task's poll ends.
    closes: PropagationWindowTokens,
}

impl FastPathState {
    const CLOSED: FastPathState = FastPathState {
        open: false,
        runtime: NO_RUNTIME,
        next: VecDeque::new(),
        closes: PropagationWindowTokens::new(),
    };
}

crate::engine::sync::thread_local! {
    static INLINE: RefCell<FastPathState> = const { RefCell::new(FastPathState::CLOSED) };
}

/// What a host holds on its fast path: the runs it runs next and the tokens it closes when its poll ends.
type Aside = (VecDeque<WeakNodeRef>, PropagationWindowTokens);

/// The fast path, open while a run or runner task is polled or a writer runs its own write; closes when dropped.
pub(crate) struct FastPathOpen {
    /// What a host paused while its body polls holds, set aside until this one closes; none unless
    /// this one opened inside such a body.
    aside: Option<Aside>,
}

/// Opens the fast path for the task polled on this thread, which runs on `runtime`; `None`
/// while one already is.
pub(crate) fn open(runtime: RuntimeKey) -> Option<FastPathOpen> {
    INLINE
        .try_with(|cell: &RefCell<FastPathState>| {
            let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
            if inline.open {
                return None;
            }
            inline.open = true;
            inline.runtime = runtime;
            // Opened inside a body whose host's fast path is paused (`pause`): what that host holds waits aside.
            let aside: Option<Aside> = (!(inline.next.is_empty() && inline.closes.is_empty()))
                .then(|| (std::mem::take(&mut inline.next), std::mem::take(&mut inline.closes)));
            Some(FastPathOpen { aside })
        })
        .ok()
        .flatten()
}

impl FastPathOpen {
    /// Runs the runs handed to this thread, then those in `queue`, back to back within the budget,
    /// and hands the rest on; each takes the control the run before it left, the first `spare_control`.
    pub(crate) fn run(
        &self,
        cx: &mut Context<'_>,
        queue: &mut VecDeque<WeakNodeRef>,
        spare_control: Option<Arc<RunControl>>,
    ) {
        self.run_as(cx, queue, PrimaryFastPathAffector::Task, spare_control);
    }

    /// Runs a writer's runs, then those in `held`, while its task has budget; `false` once the
    /// budget is spent, with the task woken and the runs left in `held`.
    fn run_writer(&self, cx: &mut Context<'_>, held: &mut VecDeque<WeakNodeRef>) -> bool {
        self.run_as(cx, held, PrimaryFastPathAffector::Writer, None)
    }

    /// Both hosts' loop: each run is its own, polled here, never by recursion; an ended run's control
    /// passes to the next while the fast path is open (spec §11.4, step 4), the last one kept as a spare.
    fn run_as(
        &self,
        cx: &mut Context<'_>,
        queue: &mut VecDeque<WeakNodeRef>,
        host: PrimaryFastPathAffector,
        spare_control: Option<Arc<RunControl>>,
    ) -> bool {
        let mut spare_control: Option<Arc<RunControl>> = spare_control;
        let done: bool = self.run_each(cx, queue, host, &mut spare_control);
        RunControl::spare(spare_control);
        done
    }

    fn run_each(
        &self,
        cx: &mut Context<'_>,
        queue: &mut VecDeque<WeakNodeRef>,
        host: PrimaryFastPathAffector,
        spare_control: &mut Option<Arc<RunControl>>,
    ) -> bool {
        // Every run the host holds waits in one place, where the budget counts it and a hand-on takes it.
        if !queue.is_empty() {
            let _ = INLINE.try_with(|cell: &RefCell<FastPathState>| {
                let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
                if inline.next.is_empty() {
                    std::mem::swap(&mut inline.next, queue);
                } else {
                    inline.next.append(queue);
                }
            });
        }
        let mut budget: Budget = Budget { host, ..Budget::default() };
        loop {
            let Some(weak) = take_next() else {
                return true;
            };
            let Some(node) = weak.upgrade() else {
                continue;
            };
            match budget.stop(cx, &node) {
                NextRunAction::Run => {}
                NextRunAction::HandOn(shares) => {
                    hand_rest_to_runners(node, weak, shares);
                    return true;
                }
                NextRunAction::Yield => {
                    hold(node, weak, queue);
                    return false;
                }
            }
            // Timed when it is the task's first, from the budget's own reading, or while its node counts as heavy.
            #[cfg(not(lithia_loom))]
            let timed: Option<std::time::Instant> = match budget.start {
                Some(start) if budget.ran == 1 => Some(start),
                _ => is_heavy(node.header()).then(std::time::Instant::now),
            };
            // The run takes over the queue's weak reference and the control the run before it left, and
            // borrows for its call this strong one, held until after it (spec §10.1).
            node.run_here(&node, weak, spare_control);
            #[cfg(not(lithia_loom))]
            if let Some(at) = timed {
                node.header().last_run_was_slow.set(at.elapsed() >= SLOW_RUN_THRESHOLD);
            }
            drop(node);
        }
    }
}

/// What a host does before its next run.
enum NextRunAction {
    /// Runs it here.
    Run,
    /// Hands it and every run held here on, in this many runner tasks.
    HandOn(usize),
    /// Keeps them for its next poll, its task woken: a writer whose cooperative budget is spent.
    Yield,
}

/// How far a host has run back to back on the fast path.
#[derive(Default)]
struct Budget {
    host: PrimaryFastPathAffector,
    ran: u32,
    /// When it took its first run; loom models read no clock.
    #[cfg(not(lithia_loom))]
    start: Option<std::time::Instant>,
}

impl Budget {
    /// Before the next run: hands what the host holds on once its measured work is worth spreading
    /// or a task's slice is spent, and yields once a writer's budget is (spec §11.4, step 4).
    fn stop(&mut self, cx: &mut Context<'_>, node: &NodeRef) -> NextRunAction {
        let ran: u32 = self.ran;
        let mut stop: NextRunAction = NextRunAction::Run;
        if ran == 0 {
            #[cfg(not(lithia_loom))]
            {
                self.start = Some(std::time::Instant::now());
            }
        } else if (ran == 1 || ran.is_multiple_of(READ_EVERY) || (self.host == PrimaryFastPathAffector::Task && ran >= MAX_RUNS_PER_SLICE))
            // The run just taken is held too.
            && let Some(shares) = self.fan_out_factor(node, 1 + held_next(), ran)
        {
            stop = NextRunAction::HandOn(shares);
        }
        if matches!(stop, NextRunAction::Run) && self.host == PrimaryFastPathAffector::Writer && !proceed(cx, ran) {
            stop = NextRunAction::Yield;
        }
        if matches!(stop, NextRunAction::Run) {
            self.ran += 1;
        }
        stop
    }

    /// Spreads what the host holds once the work it measured, projected over the `held` runs left,
    /// reaches a beat and the runtime has workers to take it; else hands a task's on past its slice.
    #[cfg(not(lithia_loom))]
    fn fan_out_factor(&self, node: &NodeRef, held: usize, ran: u32) -> Option<usize> {
        let elapsed: std::time::Duration = since(self.start, std::time::Instant::now());
        if held >= 2 {
            let work: u128 = elapsed.as_nanos() * u128::try_from(held).unwrap_or(u128::MAX) / u128::from(ran);
            let beats: usize = usize::try_from(work / REDISTRIBUTION_THRESHOLD.as_nanos()).unwrap_or(usize::MAX);
            if beats >= 1
                && let Some(shares) = spread(node, held, beats)
            {
                return Some(shares);
            }
        }
        (self.host == PrimaryFastPathAffector::Task && (elapsed >= SLICE || ran >= MAX_RUNS_PER_SLICE)).then_some(1)
    }

    /// Loom models have no clock: every run held counts as a beat, so the split is explored.
    #[cfg(lithia_loom)]
    fn fan_out_factor(&self, node: &NodeRef, held: usize, ran: u32) -> Option<usize> {
        if held >= 2
            && let Some(shares) = spread(node, held, 1)
        {
            return Some(shares);
        }
        (self.host == PrimaryFastPathAffector::Task && ran >= MAX_RUNS_PER_SLICE).then_some(1)
    }
}

/// Spends one unit of the task's cooperative budget on a writer's run; `false`, with the task
/// woken to go on, once tokio's budget is spent (spec §11.4, step 4).
#[cfg(not(lithia_loom))]
fn proceed(cx: &mut Context<'_>, _ran: u32) -> bool {
    match tokio::task::coop::poll_proceed(cx) {
        Poll::Ready(restore) => {
            restore.made_progress();
            true
        }
        Poll::Pending => false,
    }
}

/// Loom models give the thread up after every run, so a writer's resumption is explored.
#[cfg(lithia_loom)]
fn proceed(cx: &mut Context<'_>, ran: u32) -> bool {
    if ran > 0 {
        cx.waker().wake_by_ref();
    }
    ran == 0
}

/// Puts `node`, whose weak reference is `weak`, back ahead of the runs still handed to this thread,
/// in `held` for the writer's next poll.
fn hold(node: NodeRef, weak: WeakNodeRef, held: &mut VecDeque<WeakNodeRef>) {
    let mut ahead: VecDeque<WeakNodeRef> = INLINE
        .try_with(|cell: &RefCell<FastPathState>| std::mem::take(&mut cell.borrow_mut().next))
        .unwrap_or_default();
    // `weak` is `node`'s own, so it goes back as it is.
    ahead.push_front(weak);
    drop(node);
    ahead.append(held);
    *held = ahead;
}

/// The time from `at` to `now`; zero before the first reading.
#[cfg(not(lithia_loom))]
fn since(at: Option<std::time::Instant>, now: std::time::Instant) -> std::time::Duration {
    at.map_or(std::time::Duration::ZERO, |at: std::time::Instant| now - at)
}

/// Runner tasks for `held` runs worth `beats` beats: about one per worker, each holding at least a
/// beat; `None` on a runtime with one worker.
fn spread(node: &NodeRef, held: usize, beats: usize) -> Option<usize> {
    let workers: usize = workers(node);
    (workers >= 2).then(|| beats.min(workers).min(held).max(2))
}

impl Drop for FastPathOpen {
    fn drop(&mut self) {
        let mut aside: Option<Aside> = self.aside.take();
        let (mut next, mut closes): Aside = INLINE
            .try_with(|cell: &RefCell<FastPathState>| {
                let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
                inline.open = false;
                // An emptied queue keeps its buffer for the next opening, unless a wide step grew it.
                let next: VecDeque<WeakNodeRef> = if inline.next.is_empty() && inline.next.capacity() <= QUEUE_KEPT {
                    VecDeque::new()
                } else {
                    std::mem::take(&mut inline.next)
                };
                let own: Aside = (next, std::mem::take(&mut inline.closes));
                // The paused host's, back for when its body returns.
                if let Some((next, closes)) = aside.take() {
                    inline.next = next;
                    inline.closes = closes;
                }
                own
            })
            .unwrap_or_default();
        // This thread's fast path gone, the paused host's go on as if it had closed too.
        if let Some((more, tokens)) = aside {
            next.extend(more);
            closes.append(tokens);
        }
        // Runs still handed here, as after a panic, get tasks of their own.
        for weak in next {
            if let Some(node) = weak.upgrade() {
                node.spawn_run();
            }
        }
        closes.close();
    }
}

/// The fast path closed while user code polls, so a body that blocks until runs finish never waits
/// for runs only its own poll's end would start; reopened as it was when dropped.
pub(crate) struct FastPathPaused {
    /// The runtime of the host whose fast path it closed, if one was open.
    saved: Option<RuntimeKey>,
    _thread: std::marker::PhantomData<*const ()>,
}

/// Closes the fast path of this thread, if open, until the guard drops. The runs the host holds
/// wait for the body: bodies never wait on each other outside the graph (spec §11).
pub(crate) fn pause() -> FastPathPaused {
    let saved: Option<RuntimeKey> = INLINE
        .try_with(|cell: &RefCell<FastPathState>| {
            let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
            // Only the flag: what the host holds stays, set aside by any host opened meanwhile (`open`).
            inline.open.then(|| {
                inline.open = false;
                inline.runtime
            })
        })
        .ok()
        .flatten();
    FastPathPaused { saved, _thread: std::marker::PhantomData }
}

impl Drop for FastPathPaused {
    fn drop(&mut self) {
        if let Some(runtime) = self.saved.take() {
            let _ = INLINE.try_with(|cell: &RefCell<FastPathState>| {
                let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
                debug_assert!(!inline.open, "lithia: the fast path was left open while paused");
                inline.open = true;
                inline.runtime = runtime;
            });
        }
    }
}

/// A writer's `flush` of its own batch: delivers it, then runs the synchronous runs it readies of
/// its runtime while the task has budget, yielding to go on (spec §11.4, step 4).
pub(crate) struct FlushWriter {
    batch: Option<Batch>,
    scope: Arc<Scope>,
    /// The runtime it delivered on, whose runs it keeps.
    runtime: Option<RuntimeKey>,
    /// The runs it keeps once it has yielded, wherever its task is polled next.
    held: VecDeque<WeakNodeRef>,
}

impl FlushWriter {
    pub(crate) fn new(batch: Batch, scope: Arc<Scope>) -> FlushWriter {
        FlushWriter { batch: Some(batch), scope, runtime: None, held: VecDeque::new() }
    }
}

impl Future for FlushWriter {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this: &mut FlushWriter = self.get_mut();
        let here: Option<RuntimeKey> = current_runtime();
        let open: Option<FastPathOpen> = match this.batch.take() {
            Some(batch) => {
                let open: Option<FastPathOpen> = if batch.is_empty() { None } else { here.and_then(open) };
                this.runtime = here;
                crate::engine::protocol::deliver::deliver_outside(batch, &this.scope);
                open
            }
            None if this.held.is_empty() => return Poll::Ready(()),
            // It goes on only on a thread of the runtime its runs belong to.
            None => here.filter(|key: &RuntimeKey| Some(*key) == this.runtime).and_then(open),
        };
        let Some(open) = open else {
            spawn_each_held(&mut this.held);
            return Poll::Ready(());
        };
        // Its runs' deferred drops run together when the poll ends, as a runner's do (spec §10.3).
        let _drops: crate::engine::lifetime::drops::DropGatherGuard = crate::engine::lifetime::drops::gather_drops();
        let done: bool = crate::engine::context::unframed(|| {
            let done: bool = open.run_writer(cx, &mut this.held);
            // Closes the runs' tokens, their nodes' references gone (spec §10.1).
            drop(open);
            done
        });
        if done { Poll::Ready(()) } else { Poll::Pending }
    }
}

impl Drop for FlushWriter {
    fn drop(&mut self) {
        // Dropped while it holds runs, as by a `select!` that took another branch.
        spawn_each_held(&mut self.held);
    }
}

/// Gives each run in `held` a task of its own.
fn spawn_each_held(held: &mut VecDeque<WeakNodeRef>) {
    for weak in held.drain(..) {
        if let Some(node) = weak.upgrade() {
            node.spawn_run();
        }
    }
}

/// The runtime this thread runs in, if any.
#[cfg(not(lithia_loom))]
fn current_runtime() -> Option<RuntimeKey> {
    tokio::runtime::Handle::try_current().ok().map(|handle: tokio::runtime::Handle| Some(handle.id()))
}

#[cfg(lithia_loom)]
fn current_runtime() -> Option<RuntimeKey> {
    Some(RuntimeKey)
}

/// Closes a run's tokens when the task's poll ends if it runs on the fast path, else now; its
/// node's references are gone either way (spec §10.1).
pub(crate) fn close_later(closes: PropagationWindowTokens) {
    let mut closes: Option<PropagationWindowTokens> = Some(closes);
    let _ = INLINE.try_with(|cell: &RefCell<FastPathState>| {
        let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
        if inline.open
            && let Some(more) = closes.take()
        {
            inline.closes.append(more);
        }
    });
    if let Some(closes) = closes {
        closes.close();
    }
}

/// Hands a step's ready runs on: synchronous ones run here or in runner tasks of their runtime,
/// any other run in a task of its own (spec §11.4, step 4).
pub(crate) fn dispatch(mut spawns: Spawns) {
    if spawns.len() == 1 {
        let node: NodeRef = spawns.remove(0);
        if !(node.header().sync_body() && keep(std::slice::from_ref(&node))) {
            node.spawn_run();
        }
        return;
    }
    // The common case: every run synchronous, on one runtime, packed as they come.
    let first: RuntimeKey = runtime_of(&spawns[0]);
    if spawns.iter().all(|node: &NodeRef| node.header().sync_body() && runtime_of(node) == first) {
        return pack(spawns.into_vec());
    }
    let mut packs: Packs = Vec::new();
    for node in spawns {
        if !node.header().sync_body() {
            node.spawn_run();
            continue;
        }
        let key: RuntimeKey = runtime_of(&node);
        match packs.iter_mut().find(|(known, _): &&mut (RuntimeKey, Vec<NodeRef>)| *known == key) {
            Some((_, nodes)) => nodes.push(node),
            None => packs.push((key, vec![node])),
        }
    }
    for (_, nodes) in packs {
        pack(nodes);
    }
}

/// Takes synchronous runs of one runtime to run next on this thread, if its fast path is open for that runtime.
fn keep(nodes: &[NodeRef]) -> bool {
    enabled()
        && !nodes.is_empty()
        && INLINE
            .try_with(|cell: &RefCell<FastPathState>| {
                let mut inline: std::cell::RefMut<'_, FastPathState> = cell.borrow_mut();
                let fits: bool = inline.open && same_runtime(inline.runtime, runtime_of(&nodes[0]));
                if fits {
                    // Most steps ready one run, pushed as it is; more are sized for at once.
                    match nodes {
                        [node] => inline.next.push_back(Arc::downgrade(node)),
                        _ => inline.next.extend(nodes.iter().map(Arc::downgrade)),
                    }
                }
                fits
            })
            .unwrap_or(false)
}

fn take_next() -> Option<WeakNodeRef> {
    INLINE.try_with(|cell: &RefCell<FastPathState>| cell.borrow_mut().next.pop_front()).ok().flatten()
}

/// Runs handed to this thread's fast path, still to run.
fn held_next() -> usize {
    INLINE.try_with(|cell: &RefCell<FastPathState>| cell.borrow().next.len()).unwrap_or(0)
}

/// Puts synchronous runs of one runtime in one task, this one if its fast path is open for that
/// runtime or else a runner task, whose fast path spreads them once they prove worth it.
fn pack(nodes: Vec<NodeRef>) {
    // A few runs, one known to be heavy, are spread at once; more are worth a beat after their first run anyway.
    if nodes.len() <= PACK && nodes.iter().any(|node: &NodeRef| is_heavy(node.header())) {
        return spread_now(nodes);
    }
    if keep(&nodes) {
        return;
    }
    if nodes.len() == 1 || !enabled() {
        for node in nodes {
            node.spawn_run();
        }
        return;
    }
    let runtime: Option<tokio::runtime::Handle> = nodes[0].header().runtime().cloned();
    let key: RuntimeKey = runtime_of(&nodes[0]);
    let queue: VecDeque<WeakNodeRef> = nodes.iter().map(Arc::downgrade).collect();
    drop(nodes);
    spawn_runner(runtime, Runner { runtime: key, queue });
}

/// Spreads synchronous runs of one runtime at once into runner tasks, about one per worker and at
/// most `PACK` each, keeping the first share here if this task's fast path is open for that runtime.
fn spread_now(mut nodes: Vec<NodeRef>) {
    // In runners, never tasks of their own, so each run is timed again.
    let size: usize = nodes.len().div_ceil(workers(&nodes[0])).clamp(1, PACK);
    let share: usize = size.min(nodes.len());
    if keep(&nodes[..share]) {
        nodes.drain(..share);
    }
    if nodes.is_empty() {
        return;
    }
    if !enabled() {
        for node in nodes {
            node.spawn_run();
        }
        return;
    }
    let runtime: Option<tokio::runtime::Handle> = nodes[0].header().runtime().cloned();
    let key: RuntimeKey = runtime_of(&nodes[0]);
    let mut queue: VecDeque<WeakNodeRef> = VecDeque::with_capacity(size);
    for node in nodes {
        queue.push_back(Arc::downgrade(&node));
        drop(node);
        if queue.len() == size {
            spawn_runner(runtime.clone(), Runner { runtime: key, queue: std::mem::take(&mut queue) });
        }
    }
    if !queue.is_empty() {
        spawn_runner(runtime, Runner { runtime: key, queue });
    }
}

/// Hands on the runs left once the task stops, `node` (whose weak reference is `weak`) first, split
/// evenly into `shares` runner tasks, or a task of its own for a single run.
fn hand_rest_to_runners(node: NodeRef, weak: WeakNodeRef, shares: usize) {
    // Spawned from a worker, all runners but the last can be stolen at once.
    let runtime: Option<tokio::runtime::Handle> = node.header().runtime().cloned();
    let key: RuntimeKey = runtime_of(&node);
    // Moved, not copied, since a wide step hands on most of itself at every slice.
    let mut left: VecDeque<WeakNodeRef> = INLINE
        .try_with(|cell: &RefCell<FastPathState>| std::mem::take(&mut cell.borrow_mut().next))
        .unwrap_or_default();
    // `weak` is `node`'s own, so it goes on as it is.
    left.push_front(weak);
    drop(node);
    if left.len() == 1 {
        if let Some(node) = left.pop_front().and_then(|weak: WeakNodeRef| weak.upgrade()) {
            node.spawn_run();
        }
        return;
    }
    let size: usize = left.len().div_ceil(shares.max(1));
    while left.len() > size {
        let share: VecDeque<WeakNodeRef> = left.drain(..size).collect();
        spawn_runner(runtime.clone(), Runner { runtime: key, queue: share });
    }
    spawn_runner(runtime, Runner { runtime: key, queue: left });
}

/// Ready synchronous runs of one runtime, run back to back as one task.
struct Runner {
    runtime: RuntimeKey,
    queue: VecDeque<WeakNodeRef>,
}

impl Future for Runner {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this: &mut Runner = self.get_mut();
        // Its runs' deferred drops run together when the poll ends (spec §10.3).
        let _drops: crate::engine::lifetime::drops::DropGatherGuard = crate::engine::lifetime::drops::gather_drops();
        match open(this.runtime) {
            Some(open) => open.run(cx, &mut this.queue, None),
            None => {
                for weak in this.queue.drain(..) {
                    if let Some(node) = weak.upgrade() {
                        node.spawn_run();
                    }
                }
            }
        }
        Poll::Ready(())
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        // Dropped before its poll, as by a runtime shutting down: each run gets a task of its
        // own, which then ends that run as a shutdown does (spec §11.3).
        for weak in self.queue.drain(..) {
            if let Some(node) = weak.upgrade() {
                node.spawn_run();
            }
        }
    }
}

/// Spawns a runner as it is, so the runtime boxes it once.
fn spawn_runner(runtime: Option<tokio::runtime::Handle>, runner: Runner) {
    crate::engine::exec::spawn::spawn(runtime.as_ref(), runner, crate::engine::exec::spawn::RuntimeOrphan::Drop);
}

/// Loom models take the fast path unless `LITHIA_LOOM_FAST_PATH=off`, so CI checks both paths.
#[cfg(lithia_loom)]
fn enabled() -> bool {
    #[allow(clippy::disallowed_types)] // a model's configuration, read once
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LITHIA_LOOM_FAST_PATH").map_or(true, |value: String| value != "off"))
}

#[cfg(not(lithia_loom))]
fn enabled() -> bool {
    true
}

/// The key of a closed fast path, which no run matches.
#[cfg(not(lithia_loom))]
const NO_RUNTIME: RuntimeKey = None;
#[cfg(lithia_loom)]
const NO_RUNTIME: RuntimeKey = RuntimeKey;

pub(crate) fn runtime_of(node: &NodeRef) -> RuntimeKey {
    runtime_key(node.header())
}

#[cfg(not(lithia_loom))]
pub(crate) fn runtime_key(header: &crate::engine::graph::header::Header) -> RuntimeKey {
    header.runtime().map(tokio::runtime::Handle::id)
}

#[cfg(lithia_loom)]
pub(crate) fn runtime_key(_: &crate::engine::graph::header::Header) -> RuntimeKey {
    RuntimeKey
}

#[cfg(not(lithia_loom))]
fn same_runtime(open: RuntimeKey, node: RuntimeKey) -> bool {
    open.is_some() && open == node
}

#[cfg(lithia_loom)]
fn same_runtime(_: RuntimeKey, _: RuntimeKey) -> bool {
    true
}

/// Worker threads of the node's runtime; loom models count two, so a split is explored.
#[cfg(not(lithia_loom))]
fn workers(node: &NodeRef) -> usize {
    node.header().runtime().map_or(1, |handle: &tokio::runtime::Handle| handle.metrics().num_workers().max(1))
}

#[cfg(lithia_loom)]
fn workers(_: &NodeRef) -> usize {
    2
}
