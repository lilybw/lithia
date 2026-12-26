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
use crate::engine::exec::fast_path::BackToBackRuns;
use crate::engine::graph::async_block::{AsyncBlock, BlockCode};
use crate::engine::graph::identity::Identity;
use crate::engine::graph::ids::{RunId, Stamp};
use crate::engine::graph::landing::RunComparator;
use crate::engine::graph::node::{BodyCode, BoxFut, NodeRef, SyncFn, WeakNodeRef};
use crate::engine::graph::parts::{BodyAndValue, RunnableBody, StartedCode, StartedRun};
use crate::engine::graph::propagation_window::{PropagationWindowTokens, PropagationWindows};
use crate::engine::protocol::after_unlock::AfterUnlock;
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::lifecycle::{PollOutcome, RunEnd};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{EmitCollector, returned};
use crate::engine::value_cell::ValueCell;
use crate::engine::{context, protocol};

/// A panic's payload, as `catch_unwind` returns it.
pub(crate) type PanicPayload = Box<dyn Any + Send>;

/// One poll of a body: its end with a last item or without one, or not yet.
pub(super) type Polled<K> = Poll<Option<K>>;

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
    /// Ended, aborted or never started.
    Done,
}

/// The task of one run; holds its node weakly, through its control alone (spec §10.1).
pub(crate) struct RunFuture<K: NodeValue> {
    /// The runtime its task runs on, for the fast path.
    pub(super) runtime: crate::engine::exec::fast_path::RuntimeKey,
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
        BatchTarget::Scope(_) => unreachable!("lithia: a run's frame targets its run"),
    }
}

/// The body of `node`, a node of value type `K` that runs; `None` for a node of another type, or one without a body.
#[inline]
fn runnable_body<K: NodeValue>(node: &NodeRef) -> Option<&dyn RunnableBody<K>> {
    let body: &(dyn Any + Send + Sync) = node.body_as_any();
    match body.downcast_ref::<BodyAndValue<K>>() {
        Some(body) => Some(body),
        None => body.downcast_ref::<AsyncBlock<K>>().map(|block: &AsyncBlock<K>| -> &dyn RunnableBody<K> { block }),
    }
}

/// Ends a run's state, dropping its body's future.
fn stop<K: NodeValue>(state: &mut RunState<K>) {
    let ended: RunState<K> = std::mem::replace(state, RunState::Done);
    drop(ended);
}

/// Starts the run `control` of `node`, whose body is `body`: what the run took, unless it did not start, and tokens for
/// the caller to close (spec §7.3 item 1, §8).
#[inline]
fn start<K: NodeValue, Body: RunnableBody<K> + ?Sized>(
    node: &NodeRef,
    body: &Body,
    control: &Arc<RunControl>,
    work: &mut AfterUnlock,
) -> (Option<StartedRun<K>>, PropagationWindowTokens) {
    let mut started: Option<StartedRun<K>> = None;
    let mut start_body = || -> Option<(RunId, PropagationWindows)> {
        started = body.start(node.as_node());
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
            runtime: crate::engine::exec::fast_path::runtime_key(identity),
            frame: Frame::new(BatchTarget::Run(control)),
            state: RunState::Init,
            equals: None,
            emits_node: false,
            polls: 0,
        }
    }
}

impl<K: NodeValue> Future for RunFuture<K> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this: &mut RunFuture<K> = self.get_mut();
        // The poll's deferred drops run together when it ends (spec §10.3).
        let _drops: crate::engine::lifetime::drops::DropGatherGuard = crate::engine::lifetime::drops::gather_drops();
        // A run task runs the ready runs its step hands it next (spec §11.4, step 4).
        let open: Option<crate::engine::exec::fast_path::FastPathOpen> =
            crate::engine::exec::fast_path::open(this.runtime);
        // Every strong reference to the node is gone before any token closes, so a settled
        // scope never finds the node alive only because its run task is finishing (spec §10.1).
        let (polled, closes): (Poll<()>, PropagationWindowTokens) = this.poll_run(cx);
        match &open {
            Some(open) => {
                closes.close();
                open.run(cx, &mut std::collections::VecDeque::new());
            }
            None => crate::engine::exec::fast_path::close_later(closes),
        }
        polled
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
        // Dropped as this poll returns (spec §10.1).
        let upgraded: Option<NodeRef> = control.node.upgrade();
        let Some((node, body)) = upgraded.as_ref().and_then(|node: &NodeRef| Some((node, runnable_body::<K>(node)?)))
        else {
            stop(state);
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let mut closes: PropagationWindowTokens = PropagationWindowTokens::new();
        let mut work: AfterUnlock = AfterUnlock::default();
        if matches!(state, RunState::Init) {
            let (started, tokens): (Option<StartedRun<K>>, PropagationWindowTokens) =
                start(node, body, control, &mut work);
            closes.append(tokens);
            let Some(started) = started else {
                stop(state);
                return (Poll::Ready(()), closes);
            };
            *equals = started.equals;
            // The bodies' futures are boxed already.
            let prepared: Result<(RunState<K>, bool), PanicPayload> = context::entered(frame, || {
                catch_unwind(AssertUnwindSafe(|| match started.code {
                    StartedCode::Body(BodyCode::Sync { call, emits_node }) => (RunState::Sync(call), emits_node),
                    StartedCode::Body(BodyCode::Async { future, emits_node }) => (RunState::Item(future()), emits_node),
                    StartedCode::Block(BlockCode { future, emits_node }) => (RunState::Item(future), emits_node),
                }))
            });
            match prepared {
                Ok(prepared) => (*state, *emits_node) = prepared,
                Err(panic) => {
                    let batch: Batch = frame.take_batch();
                    let outcome: PollOutcome = PollOutcome::Panicked(panic_message(&*panic));
                    stop(state);
                    closes.append(protocol::lifecycle::after_poll(
                        node,
                        control,
                        batch,
                        &outcome,
                        Stamp::NONE,
                        &mut work,
                    ));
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
            stop(state);
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished, &mut work));
            return (Poll::Ready(()), closes);
        }

        control.begin_poll();
        let outcome: PollOutcome =
            poll_body(frame, node, body.value_cell(), control, (equals.as_ref(), *emits_node), || match &mut *state {
                RunState::Sync(f) => Poll::Ready(f()),
                RunState::Item(future) => future.as_mut().poll(cx),
                RunState::Init | RunState::Done => Poll::Ready(None),
            });
        let mut batch: Option<Batch> = frame.take_recorded();
        *polls = polls.saturating_add(1);
        let ended: bool = matches!(outcome, PollOutcome::Ended | PollOutcome::Panicked(_));
        // A first poll that suspends after emitting got its run under way, as an end does (spec §12).
        if ended || *polls >= 2 || matches!(outcome, PollOutcome::Suspended { emitted: true }) {
            node.diagnostics().under_way.store(true, Ordering::Release);
        }
        if ended {
            stop(state);
        }
        // Only this task writes the stamp, and `begin_poll` resets it before the next poll, so it
        // is read, not swapped out; nothing reads it once the run has ended.
        let stamp: Stamp = control.stamp.load(Ordering::SeqCst);
        closes.append(end_poll(node, control, &mut batch, &outcome, stamp, &mut work));
        if ended {
            return (Poll::Ready(()), closes);
        }
        if control.is_cancelled() {
            stop(state);
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished, &mut work));
            return (Poll::Ready(()), closes);
        }
        (Poll::Pending, closes)
    }
}

/// Delivers a poll's batch and releases or ends its run; a first poll that ended with nothing to
/// deliver does all of it in one lock section (spec §7.3 items 1–2).
#[inline]
fn end_poll(
    node: &NodeRef,
    control: &Arc<RunControl>,
    batch: &mut Option<Batch>,
    outcome: &PollOutcome,
    stamp: Stamp,
    work: &mut AfterUnlock,
) -> PropagationWindowTokens {
    // Borrowed, so a poll that recorded nothing moves no batch.
    let at_once: bool = matches!(outcome, PollOutcome::Ended)
        && !control.first_release_done()
        && batch.as_ref().is_none_or(Batch::is_empty);
    if at_once && let Some(closes) = protocol::lifecycle::end_first_poll(node, control, stamp, work) {
        return closes;
    }
    protocol::lifecycle::after_poll(node, control, batch.take().unwrap_or_default(), outcome, stamp, work)
}

/// Polls a body once with `frame` current and the fast path paused, catching a panic, and publishes the value it ends
/// with, compared with `equals`, as its emits of its node's own value are where it `emits_node` (spec §3.6, §9.1).
fn poll_body<K: NodeValue>(
    frame: &Frame,
    node: &NodeRef,
    value_cell: &ValueCell<K>,
    control: &Arc<RunControl>,
    (equals, emits_node): (Option<&Equals<K>>, bool),
    poll: impl FnOnce() -> Polled<K>,
) -> PollOutcome {
    context::entered(frame, || {
        // A body's emits are writes, each committed as it is made; one of its node's own value is compared as the value
        // it returns is, by the comparator the run started with (spec §3.6, §3.7 rule 2, §6.1).
        let sink: Option<EmitCollector> = (emits_node || node.has_outputs()).then(|| {
            let own_value: Option<RunComparator> =
                emits_node.then(|| -> RunComparator { std::rc::Rc::new(equals.cloned()) });
            EmitCollector::run(node.clone(), control.clone(), own_value)
        });
        let polled: Result<Polled<K>, PanicPayload> = {
            let _paused: crate::engine::exec::fast_path::FastPathPaused = crate::engine::exec::fast_path::pause();
            // A panic in the body ends the run and fails its node (spec §9.1).
            catch_unwind(AssertUnwindSafe(poll))
        };
        let emitted: bool = sink.as_ref().is_some_and(EmitCollector::emitted);
        drop(sink);
        match polled {
            // The value a body returns is its run's last item, after the emits it committed as it went (spec §3.6).
            Ok(Poll::Ready(Some(value))) => {
                let written = || returned(node, value_cell, control, value, equals);
                match catch_unwind(AssertUnwindSafe(written)) {
                    Ok(()) => PollOutcome::Ended,
                    Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
                }
            }
            // A run may end without a last item, and one that emitted nothing at all is a filter's (spec §3.6).
            Ok(Poll::Ready(None)) => PollOutcome::Ended,
            Ok(Poll::Pending) => PollOutcome::Suspended { emitted },
            Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
        }
    })
}

/// Runs a run of `node`, whose body is synchronous, as a plain call in the fast path's loop: its control is made in
/// the allocation of the run before's, and its steps gather into that run's drained work (spec §11.4, step 4).
pub(crate) fn run_plain<K: NodeValue>(node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns) {
    let BackToBackRuns { ended_control, step_work: work }: &mut BackToBackRuns = passed_on;
    // An async source's block is no synchronous body.
    let Some(body) = node.body_as_any().downcast_ref::<BodyAndValue<K>>() else {
        unreachable!("lithia: a node with a synchronous body keeps its value type as a runnable one");
    };
    let frame: Frame = Frame::new(BatchTarget::Run(RunControl::for_run(weak, node.identity(), ended_control.take())));
    let control: &Arc<RunControl> = run_control(&frame);
    let (started, mut closes): (Option<StartedRun<K>>, PropagationWindowTokens) = start(node, body, control, work);
    match started {
        Some(StartedRun { code: StartedCode::Body(BodyCode::Sync { call, emits_node }), equals, .. }) => {
            control.begin_poll();
            let outcome: PollOutcome =
                poll_body(&frame, node, &body.value, control, (equals.as_ref(), emits_node), || Poll::Ready(call()));
            let mut batch: Option<Batch> = frame.take_recorded();
            node.diagnostics().under_way.store(true, Ordering::Release);
            drop(call);
            // Only this thread wrote it, during the call.
            let stamp: Stamp = control.stamp.load(Ordering::SeqCst);
            closes.append(end_poll(node, control, &mut batch, &outcome, stamp, work));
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
        closes.close();
    }
}
