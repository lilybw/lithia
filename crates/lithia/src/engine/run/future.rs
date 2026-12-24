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
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{RunId, Stamp};
use crate::engine::graph::node::{
    BodyAndComparator, BodyCode, BodySlot, BoxFut, CommitOrigin, Displaced, NodeRef, RunComparator, SyncFn,
    WeakNodeRef, commit,
};
use crate::engine::graph::parts::Body;
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::lifecycle::{PollOutcome, RunEnd};
use crate::engine::run::control::RunControl;
use crate::engine::sync::MutexGuard;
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
    /// Entered around every poll, so no poll clones the run's control; its target holds it. None
    /// once the run has ended and left its control to the next run.
    pub(super) frame: Option<Frame>,
    pub(super) state: RunState<K>,
    /// The comparator the node had when the run started, which its items are compared with (spec §10.1).
    pub(super) equals: Option<Equals<K>>,
    /// Whether the body emits its node's own value itself (spec §3.6).
    pub(super) emits_node: bool,
    pub(super) polls: u32,
}

/// The control of the run `frame` belongs to.
fn run_control(frame: &Frame) -> &Arc<RunControl> {
    match &frame.target {
        BatchTarget::Run(control) => control,
        BatchTarget::Scope(_) => unreachable!("lithia: a run's frame targets its run"),
    }
}

/// The control of an ended run's frame, reset for the next run, if nothing else holds it; otherwise
/// it drops here, as it would with the run, since it serves no other (spec §7.3 item 4).
#[inline]
fn reusable(frame: Frame) -> Option<Arc<RunControl>> {
    let mut control: Arc<RunControl> = frame.into_run()?;
    Arc::get_mut(&mut control).is_some_and(RunControl::reset).then_some(control)
}

/// What `node`, a node with a body of value type `K`, keeps of its value type; `None` for a node of another type, or
/// one without a body, which never runs.
#[inline]
pub(super) fn typed<K: NodeValue>(node: &NodeRef) -> Option<&Body<K>> {
    node.typed_any().downcast_ref::<Body<K>>()
}

/// Ends a run's state, dropping its body's future.
fn stop<K: NodeValue>(state: &mut RunState<K>) {
    let ended: RunState<K> = std::mem::replace(state, RunState::Done);
    drop(ended);
}

/// Gives a starting run its code, the node's comparator and its run id, all under the code's lock, so a keyed refresh
/// replaces all of them or none; `None` if there is no code left to run (spec §8; §10.1, Keyed nodes).
fn take_code<K: NodeValue>(
    header: &Header,
    node: &Body<K>,
    taken: &mut BodySlot<K>,
    equals: &mut Option<Equals<K>>,
) -> Option<RunId> {
    let mut code: MutexGuard<'_, BodyAndComparator<K>> = node.code.lock();
    *taken = match code.body.as_ref()? {
        BodyCode::Sync { call, emits_node } => Some(BodyCode::Sync { call: call.clone(), emits_node: *emits_node }),
        BodyCode::Async { future, emits_node } => {
            Some(BodyCode::Async { future: future.clone(), emits_node: *emits_node })
        }
        // A block runs once: the run that starts it takes it.
        BodyCode::Once { .. } => code.body.take(),
    };
    equals.clone_from(&code.equals);
    Some(header.current_run.advance(Ordering::SeqCst))
}

impl<K: NodeValue> RunFuture<K> {
    /// A run of the node `node` refers to, made with that node's header; the run takes `node` over.
    pub(crate) fn new(node: WeakNodeRef, header: &Header) -> RunFuture<K> {
        let control: Arc<RunControl> = RunControl::for_run(None, node, header);
        RunFuture {
            runtime: crate::engine::exec::fast_path::runtime_key(header),
            frame: Some(Frame::new(BatchTarget::Run(control))),
            state: RunState::Init,
            equals: None,
            emits_node: false,
            polls: 0,
        }
    }

    /// The control of the ended run, reset for the next one, if nothing else holds it (spec §7.3 item 4).
    fn ended_control(&mut self) -> Option<Arc<RunControl>> {
        if !matches!(self.state, RunState::Done) {
            return None;
        }
        reusable(self.frame.take()?)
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
                // An ended run's control serves the first run polled after it here.
                let spare_control: Option<Arc<RunControl>> = this.ended_control();
                open.run(cx, &mut std::collections::VecDeque::new(), spare_control);
            }
            None => crate::engine::exec::fast_path::close_later(closes),
        }
        polled
    }
}

impl<K: NodeValue> RunFuture<K> {
    fn poll_run(&mut self, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        let RunFuture { frame, state, equals, emits_node, polls, .. } = self;
        // A run that left its control to the next one has ended too.
        let (false, Some(frame)) = (matches!(state, RunState::Done), frame.as_ref()) else {
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let control: &Arc<RunControl> = run_control(frame);
        // Only a run that can suspend is woken: a synchronous body ends within its first poll.
        if matches!(state, RunState::Item(_)) {
            control.set_waker(cx.waker());
        }
        // Dropped as this poll returns (spec §10.1).
        let upgraded: Option<NodeRef> = control.node.upgrade();
        let Some((node, typed)) = upgraded.as_ref().and_then(|node: &NodeRef| Some((node, typed::<K>(node)?))) else {
            stop(state);
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let mut closes: PropagationWindowTokens = PropagationWindowTokens::new();
        if matches!(state, RunState::Init) {
            let mut code: BodySlot<K> = None;
            closes.append(protocol::lifecycle::start_run(node, control, &mut || -> Option<RunId> {
                take_code(node.header(), typed, &mut code, equals)
            }));
            // Only a run that started has taken its code.
            let Some(code) = code else {
                stop(state);
                return (Poll::Ready(()), closes);
            };
            // The bodies' futures are boxed already.
            let prepared: Result<(RunState<K>, bool), PanicPayload> = context::entered(frame, || {
                catch_unwind(AssertUnwindSafe(|| match code {
                    BodyCode::Sync { call, emits_node } => (RunState::Sync(call), emits_node),
                    BodyCode::Async { future, emits_node } => (RunState::Item(future()), emits_node),
                    BodyCode::Once { block, emits_node } => (RunState::Item(block), emits_node),
                }))
            });
            match prepared {
                Ok(prepared) => (*state, *emits_node) = prepared,
                Err(panic) => {
                    let batch: Batch = frame.take_batch();
                    let outcome: PollOutcome = PollOutcome::Panicked(panic_message(&*panic));
                    stop(state);
                    closes.append(protocol::lifecycle::after_poll(node, control, batch, &outcome, Stamp::NONE));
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
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished));
            return (Poll::Ready(()), closes);
        }

        control.begin_poll();
        let outcome: PollOutcome =
            poll_body(frame, node, typed, control, (equals.as_ref(), *emits_node), || match &mut *state {
                RunState::Sync(f) => Poll::Ready(f()),
                RunState::Item(future) => future.as_mut().poll(cx),
                RunState::Init | RunState::Done => Poll::Ready(None),
            });
        let mut batch: Option<Batch> = frame.take_recorded();
        *polls = polls.saturating_add(1);
        let ended: bool = matches!(outcome, PollOutcome::Ended | PollOutcome::Panicked(_));
        // A first poll that suspends after emitting got its run under way, as an end does (spec §12).
        if ended || *polls >= 2 || matches!(outcome, PollOutcome::Suspended { emitted: true }) {
            node.header().diag.under_way.store(true, Ordering::Release);
        }
        if ended {
            stop(state);
        }
        // Only this task writes the stamp, and `begin_poll` resets it before the next poll, so it
        // is read, not swapped out; nothing reads it once the run has ended.
        let stamp: Stamp = control.stamp.load(Ordering::SeqCst);
        closes.append(end_poll(node, control, &mut batch, &outcome, stamp));
        if ended {
            return (Poll::Ready(()), closes);
        }
        if control.is_cancelled() {
            stop(state);
            closes.append(protocol::lifecycle::finalize(node, control, RunEnd::Finished));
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
) -> PropagationWindowTokens {
    // Borrowed, so a poll that recorded nothing moves no batch.
    let at_once: bool = matches!(outcome, PollOutcome::Ended)
        && !control.first_release_done()
        && batch.as_ref().is_none_or(Batch::is_empty);
    if at_once && let Some(closes) = protocol::lifecycle::end_first_poll(node, control, stamp) {
        return closes;
    }
    protocol::lifecycle::after_poll(node, control, batch.take().unwrap_or_default(), outcome, stamp)
}

/// Polls a body once with `frame` current and the fast path paused, catching a panic, and publishes the value it ends
/// with, compared with `equals`, as its emits of its node's own value are where it `emits_node` (spec §3.6, §9.1).
fn poll_body<K: NodeValue>(
    frame: &Frame,
    node: &NodeRef,
    typed: &Body<K>,
    control: &Arc<RunControl>,
    (equals, emits_node): (Option<&Equals<K>>, bool),
    poll: impl FnOnce() -> Polled<K>,
) -> PollOutcome {
    let header: &Header = node.header();
    context::entered(frame, || {
        // A body's emits are writes, each committed as it is made; one of its node's own value is compared as the value
        // it returns is, by the comparator the run started with (spec §3.6, §3.7 rule 2, §6.1).
        let own: Option<RunComparator> = emits_node.then(|| -> RunComparator { std::rc::Rc::new(equals.cloned()) });
        let sink: Option<crate::engine::run::emit::EmitCollector> = (own.is_some() || header.has_outputs())
            .then(|| crate::engine::run::emit::EmitCollector::run(node.clone(), control.clone(), own));
        let polled: Result<Polled<K>, PanicPayload> = {
            let _paused: crate::engine::exec::fast_path::FastPathPaused = crate::engine::exec::fast_path::pause();
            // A panic in the body ends the run and fails its node (spec §9.1).
            catch_unwind(AssertUnwindSafe(poll))
        };
        let emitted: bool = sink.as_ref().is_some_and(crate::engine::run::emit::EmitCollector::emitted);
        drop(sink);
        match polled {
            // The value a body returns is its run's last item, after the emits it committed as it went (spec §3.6).
            Ok(Poll::Ready(Some(value))) => {
                match catch_unwind(AssertUnwindSafe(|| publish(header, &typed.value, control, value, equals))) {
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

/// Runs a run of `node`, whose body is synchronous, as a plain call in the fast path's loop (spec §11.4, step 4).
pub(crate) fn run_plain<K: NodeValue>(node: &NodeRef, weak: WeakNodeRef, spare_control: &mut Option<Arc<RunControl>>) {
    let header: &Header = node.header();
    let Some(typed) = typed::<K>(node) else {
        unreachable!("lithia: a node with a synchronous body keeps its value type as a runnable one");
    };
    let frame: Frame = Frame::new(BatchTarget::Run(RunControl::for_run(spare_control.take(), weak, header)));
    let control: &Arc<RunControl> = run_control(&frame);
    let (mut code, mut equals): (BodySlot<K>, Option<Equals<K>>) = (None, None);
    let mut closes: PropagationWindowTokens =
        protocol::lifecycle::start_run(node, control, &mut || -> Option<RunId> {
            take_code(header, typed, &mut code, &mut equals)
        });
    match code {
        Some(BodyCode::Sync { call, emits_node }) => {
            control.begin_poll();
            let outcome: PollOutcome =
                poll_body(&frame, node, typed, control, (equals.as_ref(), emits_node), || Poll::Ready(call()));
            let mut batch: Option<Batch> = frame.take_recorded();
            header.diag.under_way.store(true, Ordering::Release);
            drop(call);
            // Only this thread wrote it, during the call.
            let stamp: Stamp = control.stamp.load(Ordering::SeqCst);
            closes.append(end_poll(node, control, &mut batch, &outcome, stamp));
        }
        // Each creation function fixes the chroma and the code together; a refresh brings its site's code.
        Some(BodyCode::Async { .. } | BodyCode::Once { .. }) => {
            unreachable!("lithia: a node with a synchronous body holds code of another kind")
        }
        // The run did not start.
        None => {}
    }
    // Closed when the host's poll ends, after this node's references are gone (spec §10.1).
    crate::engine::exec::fast_path::close_later(closes);
    *spare_control = reusable(frame);
}

impl<K: NodeValue> Drop for RunFuture<K> {
    fn drop(&mut self) {
        if matches!(self.state, RunState::Done) {
            return;
        }
        // Dropped before finishing: the runtime shut down (spec §11.3).
        let state: RunState<K> = std::mem::replace(&mut self.state, RunState::Done);
        // A run not done still holds its frame: only an ended run leaves it.
        let control: Option<&Arc<RunControl>> = self.frame.as_ref().map(run_control);
        let closes: PropagationWindowTokens =
            match control.and_then(|control: &Arc<RunControl>| Some((control.node.upgrade()?, control))) {
                Some((node, control)) => protocol::lifecycle::abandon(&node, control),
                None => PropagationWindowTokens::new(),
            };
        crate::engine::lifetime::drops::drop_later(state, None);
        closes.close();
    }
}

/// Publishes an item of `run` into `cell`, compared with `equals`, unless the run was superseded (spec §6.4, §7.3
/// item 4).
pub(crate) fn publish<K: NodeValue>(
    header: &Header,
    cell: &ValueCell<K>,
    run: &RunControl,
    value: K,
    equals: Option<&Equals<K>>,
) {
    let mut displaced: Displaced<K> = Displaced::default();
    {
        let _write: MutexGuard<'_, ()> = header.write_lock.lock();
        // A node with no value is a ghost, which the check below finds first (spec §10.5).
        if !run.is_cancelled() && header.current_run.load(Ordering::SeqCst) == run.id() && !header.is_ghost() {
            let _ = commit(header, cell, None, value, CommitOrigin::Item(run), equals, &mut displaced);
        } else {
            displaced.discarded = Some(value);
        }
    }
    displaced.release(header.runtime());
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;

    #[test]
    fn a_frame_gives_back_its_runs_control_for_the_next_run_only_if_nothing_else_holds_it() {
        let scope: std::sync::Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        let fresh = || -> Arc<RunControl> {
            Arc::new(RunControl::new(crate::engine::graph::node::dangling(), None, scope.clone()))
        };
        let control: Arc<RunControl> = fresh();
        let address: *const RunControl = Arc::as_ptr(&control);
        let back: Option<Arc<RunControl>> = reusable(Frame::new(BatchTarget::Run(control)));
        assert_eq!(
            back.map(|control: Arc<RunControl>| Arc::as_ptr(&control)),
            Some(address),
            "the sole holder gets it back"
        );
        let held: Arc<RunControl> = fresh();
        assert!(
            reusable(Frame::new(BatchTarget::Run(held.clone()))).is_none(),
            "a control another holds is not reused"
        );
        assert!(reusable(Frame::new(BatchTarget::Scope(scope.clone()))).is_none(), "a scope's frame has no run");
    }
}
