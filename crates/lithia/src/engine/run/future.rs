// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run future: starts a run, polls its body under its frame, publishes items and ends it (spec §8).

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use crate::NodeValue;
use crate::engine::context::{BatchTarget, Frame};
use crate::engine::exec::fast_path::{BackToBackRuns, RuntimeKey};
use crate::engine::graph::async_block::BlockCode;
use crate::engine::graph::identity::Identity;
use crate::engine::graph::ids::{self, RunId, Stamp};
use crate::engine::graph::node::{BodyCode, BoxFut, NodeRef, SyncFn, TypedNodeRef, WeakNodeRef, typed};
use crate::engine::graph::parts::{StartedCode, StartedRun};
use crate::engine::graph::propagation_window::{PropagationWindowTokens, PropagationWindows};
use crate::engine::graph::scope::HoldsNodesForNow;
use crate::engine::lifetime::ending;
use crate::engine::protocol::after_unlock::AfterUnlock;
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::lifecycle::{PollOutcome, PolledBody, RunEnd};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{
    self, EmitCollector, OwnValueGivenBy, PolledEmits, RunOfBody, Write, Written, WrittenBy,
};
use crate::engine::run::limit::TimeForLastEmission;
use crate::engine::run::load::{FirstSteps, LoadOrigin, UnstartedLoad, start_tasks, take_first_steps};
use crate::engine::{context, protocol};
use crate::testing::run_tasks::RunTaskReference;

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
    /// A source node's block that hands loads over, and does nothing else (spec §3.6).
    HandsOver(Vec<UnstartedLoad>),
    /// Ended, aborted or never started.
    Done,
}

/// The task of one run; holds its node weakly, through its control alone (spec §10.1).
pub(crate) struct RunFuture<K: NodeValue> {
    /// The runtime its task runs on, for the fast path.
    pub(super) runtime: RuntimeKey,
    /// Entered around every poll; its target is the run's control.
    pub(super) frame: Frame,
    /// The control of its run.
    pub(super) control: Arc<RunControl>,
    pub(super) state: RunState<K>,
    /// Whether the body emits (spec §3.6).
    pub(super) emits: bool,
    pub(super) time: TimeForLastEmission,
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
    /// Its body was the last of a node that runs no more: what that may write loses its support (spec §10.4).
    fn body_is_gone(&self) {
        if let Some(node) =
            RunTaskReference::upgrade(&self.control.node).filter(|node: &RunTaskReference| node.runs_no_more())
        {
            crate::engine::lifetime::support::edges::writes_no_more(node.as_node());
        }
    }

    /// A run of the node `node` refers to, whose identity is `identity`; the run takes `node` over.
    pub(crate) fn new(node: WeakNodeRef, identity: &Identity, ended: Option<Arc<RunControl>>) -> RunFuture<K> {
        let control: Arc<RunControl> = RunControl::for_run(node, identity, ended);
        RunFuture {
            runtime: crate::engine::exec::fast_path::runtime_key(identity.runtime()),
            frame: Frame::new(BatchTarget::Run(control.clone())),
            control,
            state: RunState::Init,
            emits: false,
            time: TimeForLastEmission::default(),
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
        polled_as_a_host(this.runtime, cx, |cx: &mut Context<'_>| {
            let polled: (Poll<()>, PropagationWindowTokens) = this.poll_run(cx, &mut AfterUnlock::default());
            if polled.0.is_ready() {
                this.body_is_gone();
            }
            polled
        })
    }
}

impl<K: NodeValue> RunFuture<K> {
    fn poll_run(&mut self, cx: &mut Context<'_>, work: &mut AfterUnlock) -> (Poll<()>, PropagationWindowTokens) {
        let RunFuture { frame, control, state, emits, time, .. } = self;
        if matches!(state, RunState::Done) {
            return (Poll::Ready(()), PropagationWindowTokens::new());
        }
        let frame: &Frame = frame;
        let control: &Arc<RunControl> = control;
        // Only a run that can suspend is woken: a synchronous body ends within its first poll.
        if matches!(state, RunState::Item(_)) {
            control.set_waker(cx.waker());
        }
        let _node_held: HoldsNodesForNow = control.holds_nodes_for_now();
        // Dropped as this poll returns (spec §10.1).
        let upgraded: Option<RunTaskReference> = RunTaskReference::upgrade(&control.node);
        let Some((node, typed_node)) =
            upgraded.as_ref().and_then(|node: &RunTaskReference| Some((&**node, typed::<K>(node)?)))
        else {
            stop(state, control);
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let mut closes: PropagationWindowTokens = PropagationWindowTokens::new();
        if matches!(state, RunState::Init) {
            let (started, tokens): (Option<StartedRun<K>>, PropagationWindowTokens) =
                start(node, &typed_node, control, work);
            closes.append(tokens);
            let Some(started) = started else {
                stop(state, control);
                return (Poll::Ready(()), closes);
            };
            // The bodies' futures are boxed already.
            let prepared: Result<(RunState<K>, bool), PanicPayload> = context::entered(frame, || {
                catch_unwind(AssertUnwindSafe(|| match started.code {
                    StartedCode::Body(BodyCode::Sync { call, emits }) => (RunState::Sync(call), emits),
                    StartedCode::Body(BodyCode::Async { future, emits }) => (RunState::Item(future()), emits),
                    StartedCode::Block(BlockCode::Async(future)) => (RunState::Item(future), true),
                    StartedCode::Block(BlockCode::HandsOver(loads)) => (RunState::HandsOver(loads), false),
                }))
            });
            match prepared {
                Ok(prepared) => (*state, *emits) = prepared,
                Err(panic) => {
                    let polled: PolledBody = PolledBody {
                        batch: frame.take_batch(),
                        outcome: protocol::lifecycle::end_by_panic(node, control, &panic_message(&*panic)),
                        newest: Stamp::NONE,
                        own_value: None,
                        since: ids::now(),
                        made_in: Vec::new(),
                    };
                    stop(state, control);
                    closes.append(protocol::lifecycle::after_poll(node, control, polled, work));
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
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished, work));
            return (Poll::Ready(()), closes);
        }

        let since: Stamp = ids::now();
        let (mut polled, mut emits): (Result<PollOutcome, PanicPayload>, PolledEmits) =
            poll_body(frame, node, &typed_node, control, *emits, || match &mut *state {
                RunState::Sync(f) => Poll::Ready(f()),
                RunState::Item(future) => future.as_mut().poll(cx),
                RunState::Init | RunState::HandsOver(_) | RunState::Done => Poll::Ready(None),
            });
        // What it emits just as its time is over still counts.
        let time_is_over: bool = matches!(polled, Ok(PollOutcome::Suspended { .. })) && time.is_over(node, cx);
        if time_is_over {
            if emits.own_value.is_none() {
                crate::engine::diag::stopped_without_last_emission(node.identity().site);
            }
            polled = Ok(PollOutcome::Ended);
        }
        if let RunState::HandsOver(loads) = state {
            emits.loads.append(loads);
        }
        let ended: bool = !matches!(polled, Ok(PollOutcome::Suspended { .. }));
        if ended {
            stop(state, control);
        }
        closes.append(end_poll(node, control, frame.take_recorded(), polled, emits, since, work));
        if time_is_over {
            ending::end_after_last_emission(node);
        }
        if ended {
            return (Poll::Ready(()), closes);
        }
        if control.is_cancelled() {
            stop(state, control);
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished, work));
            return (Poll::Ready(()), closes);
        }
        (Poll::Pending, closes)
    }
}

/// Takes the first step of each load a poll handed over, delivers the poll's batch and releases or ends its run, then
/// starts the loads that go on; a first poll that ended with nothing to deliver ends in one lock section (spec §7.3
/// items 1–2).
#[inline]
fn end_poll(
    node: &NodeRef,
    control: &Arc<RunControl>,
    batch: Option<Batch>,
    polled: Result<PollOutcome, PanicPayload>,
    mut emits: PolledEmits,
    since: Stamp,
    work: &mut AfterUnlock,
) -> PropagationWindowTokens {
    let outcome: PollOutcome = polled.unwrap_or_else(|panic: PanicPayload| {
        protocol::lifecycle::end_by_panic(node, control, &panic_message(&*panic))
    });
    let mut batch: Option<Batch> = batch;
    let mut steps: FirstSteps = FirstSteps::default();
    // What the body handed over goes on, whether it panicked since or not (spec §9.1). Most polls hand nothing over.
    if !emits.loads.is_empty() {
        let origin: Arc<LoadOrigin> = Arc::new(LoadOrigin::of_an_emit(node, control));
        steps = take_first_steps(node, &origin, &mut emits, batch.get_or_insert_default());
    }
    let (PolledEmits { newest, own_value, .. }, FirstSteps { go_on, made_in }): (PolledEmits, FirstSteps) =
        (emits, steps);
    // Borrowed, so a poll that recorded nothing moves no batch.
    let at_once: bool = matches!(outcome, PollOutcome::Ended)
        && !control.first_release_done()
        && batch.as_ref().is_none_or(Batch::is_empty);
    let ended: Option<PropagationWindowTokens> = if at_once {
        protocol::lifecycle::end_first_poll(node, control, (newest, since), own_value.as_ref(), work)
    } else {
        None
    };
    let closes: PropagationWindowTokens = ended.unwrap_or_else(|| {
        let batch: Batch = batch.unwrap_or_default();
        let polled: PolledBody = PolledBody { batch, outcome, newest, own_value, since, made_in };
        protocol::lifecycle::after_poll(node, control, polled, work)
    });
    start_tasks(node, go_on);
    closes
}

/// Polls a body once with `frame` current and the fast path paused, catching a panic, and publishes the value it ends
/// with; returns how the poll ended, and what it emitted (spec §3.6, §9.1).
fn poll_body<K: NodeValue>(
    frame: &Frame,
    node: &NodeRef,
    typed_node: &TypedNodeRef<K>,
    control: &Arc<RunControl>,
    emits: bool,
    poll: impl FnOnce() -> BodyPoll<K>,
) -> (Result<PollOutcome, PanicPayload>, PolledEmits) {
    context::entered(frame, || {
        // A body's emits are writes, each committed as it is made (spec §3.6, §3.7 rule 2, §6.1).
        let sink: Option<EmitCollector> =
            emits.then(|| EmitCollector::run(node.clone(), control.clone(), RunOfBody::of(node.as_node(), control)));
        let polled: Result<BodyPoll<K>, PanicPayload> = {
            let _paused: crate::engine::exec::fast_path::FastPathPaused = crate::engine::exec::fast_path::pause();
            // A panic in the body ends the run and fails its node (spec §9.1).
            catch_unwind(AssertUnwindSafe(poll))
        };
        let mut emits: PolledEmits = sink.map(EmitCollector::finish).unwrap_or_default();
        let outcome: Result<PollOutcome, PanicPayload> = match polled {
            // The value a body returns is its run's last item, after the emits it committed as it went (spec §3.6).
            Ok(Poll::Ready(Some(value))) => {
                // Compared, as an emit is, by the node's comparator as it is now (spec §10.1).
                let write: Write<'_> = Write { by: WrittenBy::Run(control), output: None };
                let written =
                    || emit::write_own(node.as_node(), typed_node.value(), typed_node.comparator(), &write, value);
                match catch_unwind(AssertUnwindSafe(written)) {
                    Ok(written) => {
                        emits.newest =
                            emits.newest.max(written.and_then(|written: Written| written.landed).unwrap_or_default());
                        emits.own_value = Some(OwnValueGivenBy::Body);
                        Ok(PollOutcome::Ended)
                    }
                    Err(panic) => Err(panic),
                }
            }
            // A run may end without a last item, and one that emitted nothing at all is a filter's (spec §3.6).
            Ok(Poll::Ready(None)) => Ok(PollOutcome::Ended),
            Ok(Poll::Pending) => Ok(PollOutcome::Suspended { emitted: emits.emitted }),
            Err(panic) => Err(panic),
        };
        (outcome, emits)
    })
}

/// Runs a run of `node`, whose body is synchronous, in the fast path's loop: its control is made in the allocation
/// of the run before's, and its steps gather into that run's drained work (spec §11.4, step 4).
pub(crate) fn run_plain<K: NodeValue>(node: &NodeRef, weak: WeakNodeRef, passed_on: &mut BackToBackRuns) {
    let BackToBackRuns { ended_control, step_work }: &mut BackToBackRuns = passed_on;
    let mut task: RunFuture<K> = RunFuture::new(weak, node.identity(), ended_control.take());
    // A synchronous body ends within its first poll, so nothing is left to wake.
    let (_, closes): (Poll<()>, PropagationWindowTokens) =
        task.poll_run(&mut Context::from_waker(Waker::noop()), step_work);
    task.body_is_gone();
    // Closed when the host's poll ends, after this node's references are gone (spec §10.1).
    crate::engine::exec::fast_path::close_later(closes);
    *ended_control = Some(task.control.clone());
}

impl<K: NodeValue> Drop for RunFuture<K> {
    fn drop(&mut self) {
        if matches!(self.state, RunState::Done) {
            return;
        }
        // Dropped before finishing: the runtime shut down (spec §11.3).
        let state: RunState<K> = std::mem::replace(&mut self.state, RunState::Done);
        let control: &Arc<RunControl> = &self.control;
        let closes: PropagationWindowTokens = match RunTaskReference::upgrade(&control.node) {
            Some(node) => protocol::lifecycle::abandon(&node, control),
            None => PropagationWindowTokens::new(),
        };
        crate::engine::lifetime::drops::drop_later(state, None);
        control.body_is_gone();
        self.body_is_gone();
        closes.close();
    }
}
