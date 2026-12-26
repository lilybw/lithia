// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run future: starts a run, polls its body under its frame, publishes items and ends it (spec §8).

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};

use crate::NodeValue;
use crate::api::options::Equals;
use crate::engine::context::{BatchTarget, Frame};
use crate::engine::exec::fast_path::{BackToBackRuns, RuntimeKey};
use crate::engine::graph::async_block::BlockCode;
use crate::engine::graph::identity::Identity;
use crate::engine::graph::ids::{self, RunId, Stamp};
use crate::engine::graph::landing::RunComparator;
use crate::engine::graph::node::{BodyCode, BoxFut, NodeRef, SyncFn, TypedNodeRef, WeakNodeRef, typed};
use crate::engine::graph::parts::{StartedCode, StartedRun};
use crate::engine::graph::propagation_window::{PropagationWindowTokens, PropagationWindows};
use crate::engine::graph::scope::HoldsNodesForNow;
use crate::engine::protocol::after_unlock::AfterUnlock;
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::deliver::ServedPropagationWindows;
use crate::engine::protocol::lifecycle::{PollOutcome, PolledBody, RunEnd};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{EmitCollector, PolledEmits, RunOfBody, returned};
use crate::engine::run::load::{HandedOver, UnstartedLoad, hand_over, start_tasks};
use crate::engine::value_cell::ValueCell;
use crate::engine::{context, protocol};

/// A panic's payload, as `catch_unwind` returns it.
pub(crate) type PanicPayload = Box<dyn Any + Send>;

/// One poll of a body: its end with a last item or without one, or not yet.
pub(super) type BodyPoll<K> = Poll<Option<K>>;

/// Extracts the message of a caught panic.
pub(crate) fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "panic with a non-string payload".to_string()
    }
}

pub(super) enum RunState<K: NodeValue> {
    /// Not started yet.
    Init,
    /// A synchronous body, called within one poll.
    Sync(SyncFn<K>),
    /// An async body or an async source block, which ends with its run's last item, or none.
    Item(BoxFut<Option<K>>),
    /// A source node's block that ran in the call which made its node: what it handed over (spec §3.6).
    Ran(Vec<UnstartedLoad>),
    /// Ended, aborted or never started.
    Done,
}

/// The task of one run; holds its node weakly, through its control alone (spec §10.1).
pub(crate) struct RunFuture<K: NodeValue> {
    /// The runtime its task runs on, for the fast path.
    pub(super) runtime: RuntimeKey,
    /// Entered around every poll, so no poll clones the run's control; its target holds it.
    pub(super) frame: Frame,
    pub(super) state: RunState<K>,
    /// The comparator the node had when the run started, which its items are compared with (spec §10.1).
    pub(super) equals: Option<Equals<K>>,
    /// Whether the body emits its node's own value itself (spec §3.6).
    pub(super) emits_node: bool,
    pub(super) polls: u32,
}

/// The control of the run `frame` belongs to.
#[inline]
fn run_control(frame: &Frame) -> &Arc<RunControl> {
    match &frame.target {
        BatchTarget::Run(control) => control,
        _ => unreachable!("lithia: a run's frame targets its run"),
    }
}

/// Ends the state of the run `control`, dropping its body's future.
fn stop<K: NodeValue>(state: &mut RunState<K>, control: &RunControl) {
    let ended: RunState<K> = std::mem::replace(state, RunState::Done);
    drop(ended);
    control.body_is_gone();
}

/// Starts the run `control` of `node`, typed as `typed_node`: what the run took, unless it did not start, and tokens
/// for the caller to close (spec §7.3 item 1, §8).
#[inline]
fn start<K: NodeValue>(
    node: &NodeRef,
    typed_node: &TypedNodeRef<K>,
    control: &Arc<RunControl>,
    work: &mut AfterUnlock,
) -> (Option<StartedRun<K>>, PropagationWindowTokens) {
    let mut started: Option<StartedRun<K>> = None;
    let mut start_body = || -> Option<(RunId, PropagationWindows)> {
        started = typed_node.start();
        started.as_mut().map(|run: &mut StartedRun<K>| (run.id, std::mem::take(&mut run.left_alone)))
    };
    let closes: PropagationWindowTokens = protocol::lifecycle::start_run(node, control, &mut start_body, work);
    (started, closes)
}

impl<K: NodeValue> RunFuture<K> {
    /// A run of the node `node` refers to, whose identity is `identity`; the run takes `node` over.
    pub(crate) fn new(node: WeakNodeRef, identity: &Identity) -> RunFuture<K> {
        let control: Arc<RunControl> = RunControl::for_run(node, identity, None);
        RunFuture {
            runtime: crate::engine::exec::fast_path::runtime_key(identity.runtime()),
            frame: Frame::new(BatchTarget::Run(control)),
            state: RunState::Init,
            equals: None,
            emits_node: false,
            polls: 0,
        }
    }
}

/// Polls a task on `runtime` by `poll`, which returns the tokens to close once it holds no node, then what its steps hand
/// it: the ready runs, and the deferred drops, together (spec §10.3, §11.4 step 4).
pub(super) fn polled_as_a_host(
    runtime: RuntimeKey,
    cx: &mut Context<'_>,
    poll: impl FnOnce(&mut Context<'_>) -> (Poll<()>, PropagationWindowTokens),
) -> Poll<()> {
    let _drops: crate::engine::lifetime::drops::DropGatherGuard = crate::engine::lifetime::drops::gather_drops();
    let open: Option<crate::engine::exec::fast_path::FastPathOpen> = crate::engine::exec::fast_path::open(runtime);
    // Every strong reference to the node is gone before any token closes, so a settled
    // scope never finds the node alive only because its run task is finishing (spec §10.1).
    let (polled, closes): (Poll<()>, PropagationWindowTokens) = poll(cx);
    match &open {
        Some(open) => {
            closes.close();
            open.run(cx, &mut std::collections::VecDeque::new());
        }
        None => crate::engine::exec::fast_path::close_later(closes),
    }
    polled
}

impl<K: NodeValue> Future for RunFuture<K> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this: &mut RunFuture<K> = self.get_mut();
        polled_as_a_host(this.runtime, cx, |cx: &mut Context<'_>| this.poll_run(cx))
    }
}

impl<K: NodeValue> RunFuture<K> {
    fn poll_run(&mut self, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        let RunFuture { frame, state, equals, emits_node, polls, .. } = self;
        if matches!(state, RunState::Done) {
            return (Poll::Ready(()), PropagationWindowTokens::new());
        }
        let frame: &Frame = frame;
        let control: &Arc<RunControl> = run_control(frame);
        // Only a run that can suspend is woken: a synchronous body ends within its first poll.
        if matches!(state, RunState::Item(_)) {
            control.set_waker(cx.waker());
        }
        let _node_held: HoldsNodesForNow = control.holds_nodes_for_now();
        // Dropped as this poll returns (spec §10.1).
        let upgraded: Option<NodeRef> = control.node.upgrade();
        let Some((node, typed_node)) = upgraded.as_ref().and_then(|node: &NodeRef| Some((node, typed::<K>(node)?)))
        else {
            stop(state, control);
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let mut closes: PropagationWindowTokens = PropagationWindowTokens::new();
        let mut work: AfterUnlock = AfterUnlock::default();
        if matches!(state, RunState::Init) {
            let (started, tokens): (Option<StartedRun<K>>, PropagationWindowTokens) =
                start(node, &typed_node, control, &mut work);
            closes.append(tokens);
            let Some(started) = started else {
                stop(state, control);
                return (Poll::Ready(()), closes);
            };
            *equals = started.equals;
            // The bodies' futures are boxed already.
            let prepared: Result<(RunState<K>, bool), PanicPayload> = context::entered(frame, || {
                catch_unwind(AssertUnwindSafe(|| match started.code {
                    StartedCode::Body(BodyCode::Sync { call, emits_node }) => (RunState::Sync(call), emits_node),
                    StartedCode::Body(BodyCode::Async { future, emits_node }) => (RunState::Item(future()), emits_node),
                    StartedCode::Block(BlockCode::Async { future, emits_node }) => (RunState::Item(future), emits_node),
                    StartedCode::Block(BlockCode::Ran(loads)) => (RunState::Ran(loads), false),
                }))
            });
            match prepared {
                Ok(prepared) => (*state, *emits_node) = prepared,
                Err(panic) => {
                    let polled: PolledBody = PolledBody {
                        batch: frame.take_batch(),
                        outcome: PollOutcome::Panicked(panic_message(&*panic)),
                        newest: Stamp::NONE,
                        since: ids::now(),
                        opened: Vec::new(),
                    };
                    stop(state, control);
                    closes.append(protocol::lifecycle::after_poll(node, control, polled, &mut work));
                    return (Poll::Ready(()), closes);
                }
            }
            // What building the state recorded is dropped, never delivered with the poll's batch.
            drop(frame.take_recorded());
            // A cancel before this point finds no waker; the check after the poll catches it.
            if matches!(state, RunState::Item(_)) {
                control.set_waker(cx.waker());
            }
        } else if control.is_cancelled() {
            stop(state, control);
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished, &mut work));
            return (Poll::Ready(()), closes);
        }

        let since: Stamp = ids::now();
        let (outcome, mut emits): (PollOutcome, PolledEmits) =
            poll_body(frame, node, typed_node.value(), control, (equals.as_ref(), *emits_node), || match &mut *state {
                RunState::Sync(f) => Poll::Ready(f()),
                RunState::Item(future) => future.as_mut().poll(cx),
                RunState::Init | RunState::Ran(_) | RunState::Done => Poll::Ready(None),
            });
        if let RunState::Ran(loads) = state {
            emits.loads.append(loads);
        }
        *polls = polls.saturating_add(1);
        let ended: bool = matches!(outcome, PollOutcome::Ended | PollOutcome::Panicked(_));
        // A first poll that suspends after emitting got its run under way, as an end does (spec §12).
        if ended || *polls >= 2 || matches!(outcome, PollOutcome::Suspended { emitted: true }) {
            node.diagnostics().under_way.store(true, Ordering::Release);
        }
        if ended {
            stop(state, control);
        }
        closes.append(end_poll(node, control, frame.take_recorded(), outcome, emits, since, &mut work));
        if ended {
            return (Poll::Ready(()), closes);
        }
        if control.is_cancelled() {
            stop(state, control);
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished, &mut work));
            return (Poll::Ready(()), closes);
        }
        (Poll::Pending, closes)
    }
}

/// Delivers a poll's batch and releases or ends its run, then starts the loads the poll handed over; a first poll that
/// ended with nothing to deliver does all of it in one lock section (spec §7.3 items 1–2).
#[inline]
fn end_poll(
    node: &NodeRef,
    control: &Arc<RunControl>,
    batch: Option<Batch>,
    outcome: PollOutcome,
    emits: PolledEmits,
    since: Stamp,
    work: &mut AfterUnlock,
) -> PropagationWindowTokens {
    let PolledEmits { newest, loads, .. }: PolledEmits = emits;
    // A panic fails what the body handed them to, and drops them.
    let loads: Vec<UnstartedLoad> = if matches!(outcome, PollOutcome::Panicked(_)) { Vec::new() } else { loads };
    let HandedOver { tasks, windows, mut closes }: HandedOver = hand_over(node, control, loads);
    // Borrowed, so a poll that recorded nothing moves no batch.
    let at_once: bool = matches!(outcome, PollOutcome::Ended)
        && !control.first_release_done()
        && batch.as_ref().is_none_or(Batch::is_empty);
    let ended: Option<PropagationWindowTokens> =
        if at_once { protocol::lifecycle::end_first_poll(node, control, (newest, since), work) } else { None };
    closes.append(ended.unwrap_or_else(|| {
        // A run's first poll releases the windows it serves itself.
        let opened: ServedPropagationWindows = if control.first_release_done() { windows } else { Vec::new() };
        let polled: PolledBody = PolledBody { batch: batch.unwrap_or_default(), outcome, newest, since, opened };
        protocol::lifecycle::after_poll(node, control, polled, work)
    }));
    start_tasks(node, tasks);
    closes
}

/// Polls a body once with `frame` current and the fast path paused, catching a panic, and publishes the value it ends
/// with, compared with `equals`, as its emits of its node's own value are where it `emits_node` (spec §3.6, §9.1); how
/// the poll ended, and what it emitted.
fn poll_body<K: NodeValue>(
    frame: &Frame,
    node: &NodeRef,
    value_cell: &ValueCell<K>,
    control: &Arc<RunControl>,
    (equals, emits_node): (Option<&Equals<K>>, bool),
    poll: impl FnOnce() -> BodyPoll<K>,
) -> (PollOutcome, PolledEmits) {
    context::entered(frame, || {
        // A body's emits are writes, each committed as it is made; one of its node's own value is compared as the value
        // it returns is, by the comparator the run started with (spec §3.6, §3.7 rule 2, §6.1).
        let sink: Option<EmitCollector> = (emits_node || node.has_outputs()).then(|| {
            let own_value: Option<RunComparator> =
                emits_node.then(|| -> RunComparator { std::rc::Rc::new(equals.cloned()) });
            EmitCollector::run(node.clone(), control.clone(), RunOfBody::of(node.as_node(), control), own_value)
        });
        let polled: Result<BodyPoll<K>, PanicPayload> = {
            let _paused: crate::engine::exec::fast_path::FastPathPaused = crate::engine::exec::fast_path::pause();
            // A panic in the body ends the run and fails its node (spec §9.1).
            catch_unwind(AssertUnwindSafe(poll))
        };
        let mut emits: PolledEmits = sink.map(EmitCollector::finish).unwrap_or_default();
        let outcome: PollOutcome = match polled {
            // The value a body returns is its run's last item, after the emits it committed as it went (spec §3.6).
            Ok(Poll::Ready(Some(value))) => {
                let written = || returned(node, value_cell, control, value, equals);
                match catch_unwind(AssertUnwindSafe(written)) {
                    Ok(stamp) => {
                        emits.newest = emits.newest.max(stamp);
                        PollOutcome::Ended
                    }
                    Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
                }
            }
            // A run may end without a last item, and one that emitted nothing at all is a filter's (spec §3.6).
            Ok(Poll::Ready(None)) => PollOutcome::Ended,
            Ok(Poll::Pending) => PollOutcome::Suspended { emitted: emits.emitted },
            Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
        };
        (outcome, emits)
    })
}

/// Runs a run of `node`, whose body is synchronous, as a plain call in the fast path's loop: its control is made in
/// the allocation of the run before's, and its steps gather into that run's drained work (spec §11.4, step 4).
pub(crate) fn run_plain<K: NodeValue>(node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns) {
    let BackToBackRuns { ended_control, step_work: work }: &mut BackToBackRuns = passed_on;
    let Some(typed_node) = typed::<K>(node) else {
        unreachable!("lithia: a node with a synchronous body keeps its value type as a runnable one");
    };
    let frame: Frame = Frame::new(BatchTarget::Run(RunControl::for_run(weak, node.identity(), ended_control.take())));
    let control: &Arc<RunControl> = run_control(&frame);
    let (started, mut closes): (Option<StartedRun<K>>, PropagationWindowTokens) =
        start(node, &typed_node, control, work);
    match started {
        Some(StartedRun { code: StartedCode::Body(BodyCode::Sync { call, emits_node }), equals, .. }) => {
            let since: Stamp = ids::now();
            let (outcome, emits): (PollOutcome, PolledEmits) =
                poll_body(&frame, node, typed_node.value(), control, (equals.as_ref(), emits_node), || {
                    Poll::Ready(call())
                });
            node.diagnostics().under_way.store(true, Ordering::Release);
            drop(call);
            control.body_is_gone();
            closes.append(end_poll(node, control, frame.take_recorded(), outcome, emits, since, work));
        }
        // Each creation function fixes the chroma and the code together; a refresh brings its site's code.
        Some(_) => {
            unreachable!("lithia: a node with a synchronous body holds code of another kind")
        }
        // The run did not start.
        None => {}
    }
    // Closed when the host's poll ends, after this node's references are gone (spec §10.1).
    crate::engine::exec::fast_path::close_later(closes);
    if let BatchTarget::Run(control) = frame.target {
        *ended_control = Some(control);
    }
}

impl<K: NodeValue> Drop for RunFuture<K> {
    fn drop(&mut self) {
        if matches!(self.state, RunState::Done) {
            return;
        }
        // Dropped before finishing: the runtime shut down (spec §11.3).
        let state: RunState<K> = std::mem::replace(&mut self.state, RunState::Done);
        let control: &Arc<RunControl> = run_control(&self.frame);
        let closes: PropagationWindowTokens = match control.node.upgrade() {
            Some(node) => protocol::lifecycle::abandon(&node, control),
            None => PropagationWindowTokens::new(),
        };
        crate::engine::lifetime::drops::drop_later(state, None);
        control.body_is_gone();
        closes.close();
    }
}
