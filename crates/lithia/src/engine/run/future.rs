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
use crate::engine::context::{Frame, Target};
use crate::engine::graph::epoch::Tokens;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::{RunId, Stamp};
use crate::engine::graph::node::{
    AsyncFn, Body, BodyAndComparator, BoxFut, CommitOrigin, Displaced, GenFn, Node, NodeRef, SyncFn, WeakNodeRef,
};
use crate::engine::protocol::batch::Batch;
use crate::engine::protocol::lifecycle::{PollOutcome, RunEnd};
use crate::engine::run::control::RunControl;
use crate::engine::run::yielder::Yielder;
use crate::engine::sync::MutexGuard;
use crate::engine::{context, protocol};

/// A panic's payload, as `catch_unwind` returns it.
pub(crate) type PanicPayload = Box<dyn Any + Send>;

/// One poll of a body: an item, the end of a generator, or not yet.
pub(super) type Polled<K> = Poll<Option<K>>;
/// The body a plain call takes: a synchronous one, one of another kind, or none once disposed.
type PlainBody<K> = Option<Result<SyncFn<K>, ()>>;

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
    /// Started already, its body not yet taken: a plain call's run whose body turned out not synchronous.
    Started,
    /// A synchronous body, called within one poll.
    Sync(SyncFn<K>),
    /// An async body or an async source block, which ends with its item.
    Item(BoxFut<K>),
    /// A generator, whose items go out through its yielder.
    Items(BoxFut<()>),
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
    pub(super) polls: u32,
}

/// The control of the run `frame` belongs to.
fn control(frame: &Frame) -> &Arc<RunControl> {
    match &frame.target {
        Target::Run(shared) => shared,
        Target::Scope(_) => unreachable!("lithia: a run's frame targets its run"),
    }
}

/// The control of an ended run's frame, reset for the next run, if nothing else holds it; otherwise
/// it drops here, as it would with the run, since it serves no other (spec §7.3 item 4).
#[inline]
fn reusable(frame: Frame) -> Option<Arc<RunControl>> {
    let mut shared: Arc<RunControl> = frame.into_run()?;
    Arc::get_mut(&mut shared).is_some_and(RunControl::reset).then_some(shared)
}

/// `node` as the node of value type `K` it is; `None` only for a node of another type.
pub(super) fn typed<K: NodeValue>(node: &NodeRef) -> Option<&Node<K>> {
    node.as_any().downcast_ref::<Node<K>>()
}

/// Ends a run's state, dropping its body's future.
fn stop<K: NodeValue>(state: &mut RunState<K>) {
    let ended: RunState<K> = std::mem::replace(state, RunState::Done);
    drop(ended);
}

/// Builds the run's state from the node's body, and takes its comparator, both under one lock; a keyed refresh
/// replacing them afterwards reaches the next run (spec §10.1, Keyed nodes).
fn prepare<K: NodeValue>(node: &Node<K>, shared: &Arc<RunControl>, equals: &mut Option<Equals<K>>) -> RunState<K> {
    let mut code: MutexGuard<'_, BodyAndComparator<K>> = node.code.lock();
    equals.clone_from(&code.equals);
    let yielder = |equals: &Option<Equals<K>>| -> Yielder<K> {
        Yielder { shared: shared.clone(), equals: equals.clone(), item: std::marker::PhantomData }
    };
    match code.body.as_ref() {
        Some(Body::Sync(f)) => return RunState::Sync(f.clone()),
        // The bodies' futures are boxed already; their output is mapped as they are polled.
        Some(Body::Async(f)) => {
            let f: AsyncFn<K> = f.clone();
            drop(code);
            return RunState::Item(f());
        }
        Some(Body::Gen(f)) => {
            let f: GenFn<K> = f.clone();
            drop(code);
            return RunState::Items(f(yielder(equals)));
        }
        _ => {}
    }
    match code.body.take() {
        Some(Body::Once(future)) => RunState::Item(future),
        Some(Body::OnceGen(start)) => {
            drop(code);
            RunState::Items(start(yielder(equals)))
        }
        _ => RunState::Done,
    }
}

impl<K: NodeValue> RunFuture<K> {
    /// A run of the node `node` refers to, made with that node's header and the control `kept` an
    /// ended run left, if any; the run takes `node` over.
    pub(crate) fn new(node: WeakNodeRef, header: &Header, kept: Option<Arc<RunControl>>) -> RunFuture<K> {
        let expected: RunId = if header.kind == crate::engine::graph::header::Kind::AsyncSource {
            header.block_run.load(Ordering::SeqCst)
        } else {
            RunId::NONE
        };
        let shared: Arc<RunControl> = RunControl::for_run(kept, node, header, expected);
        RunFuture {
            runtime: crate::engine::exec::fast_path::runtime_key(header),
            frame: Some(Frame::new(Target::Run(shared))),
            state: RunState::Init,
            equals: None,
            polls: 0,
        }
    }

    /// The control of the ended run, reset for the next one, if nothing else holds it (spec §7.3 item 4).
    pub(crate) fn ended_control(&mut self) -> Option<Arc<RunControl>> {
        if !matches!(self.state, RunState::Done) {
            return None;
        }
        reusable(self.frame.take()?)
    }

    /// Polls the run once; `held`, a strong reference to its node that the caller holds across the
    /// poll, spares it an upgrade (spec §10.1).
    pub(crate) fn poll_with(&mut self, cx: &mut Context<'_>, held: Option<&NodeRef>) -> Poll<()> {
        // The poll's deferred drops run together when it ends (spec §10.3).
        let _drops: crate::engine::lifetime::drops::DropBatch = crate::engine::lifetime::drops::gather();
        // A run task runs the ready runs its step hands it next (spec §11.4, step 4); a run it
        // polls that way opens nothing of its own.
        let open: Option<crate::engine::exec::fast_path::FastPathOpen> =
            crate::engine::exec::fast_path::open(self.runtime);
        // Only a run loop, whose fast path is open, lends its reference: it closes these tokens
        // after dropping that reference.
        debug_assert!(held.is_none() || open.is_none(), "lithia: a run lent a reference opened the fast path");
        // Every strong reference to the node is gone before any token closes, so a settled
        // scope never finds the node alive only because its run task is finishing (spec §10.1).
        let (polled, closes): (Poll<()>, Tokens) = self.poll_run(cx, held);
        match &open {
            Some(open) => {
                closes.close();
                // An ended run's control serves the first run polled after it here.
                let kept: Option<Arc<RunControl>> = self.ended_control();
                open.run(cx, &mut std::collections::VecDeque::new(), kept);
            }
            None => crate::engine::exec::fast_path::close_later(closes),
        }
        polled
    }
}

impl<K: NodeValue> Future for RunFuture<K> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.get_mut().poll_with(cx, None)
    }
}

impl<K: NodeValue> RunFuture<K> {
    fn poll_run(&mut self, cx: &mut Context<'_>, held: Option<&NodeRef>) -> (Poll<()>, Tokens) {
        let RunFuture { frame, state, equals, polls, .. } = self;
        // A run that left its control to the next one has ended too.
        let (false, Some(frame)) = (matches!(state, RunState::Done), frame.as_ref()) else {
            return (Poll::Ready(()), Tokens::new());
        };
        let shared: &Arc<RunControl> = control(frame);
        // Only a run that can suspend is woken: a synchronous body ends within its first poll.
        if matches!(state, RunState::Item(_) | RunState::Items(_)) {
            shared.set_waker(cx.waker());
        }
        // A lent reference outlives this poll; an upgraded one drops as it returns (spec §10.1).
        let upgraded: Option<NodeRef> = if held.is_some() { None } else { shared.node.upgrade() };
        let Some((node, typed)) = held.or(upgraded.as_ref()).and_then(|node: &NodeRef| Some((node, typed::<K>(node)?)))
        else {
            stop(state);
            return (Poll::Ready(()), Tokens::new());
        };
        let mut closes: Tokens = Tokens::new();
        if matches!(state, RunState::Init | RunState::Started) {
            if matches!(state, RunState::Init) {
                let (started, pending): (bool, Tokens) = protocol::lifecycle::start_run(node, shared);
                closes.append(pending);
                if !started {
                    stop(state);
                    return (Poll::Ready(()), closes);
                }
            }
            let prepared: Result<RunState<K>, PanicPayload> =
                context::entered(frame, || catch_unwind(AssertUnwindSafe(|| prepare(typed, shared, equals))));
            match prepared {
                Ok(prepared) => *state = prepared,
                Err(panic) => {
                    let batch: Batch = frame.take_batch();
                    let outcome: PollOutcome = PollOutcome::Panicked(panic_message(&*panic));
                    stop(state);
                    closes.append(protocol::lifecycle::after_poll(node, shared, batch, &outcome, Stamp::NONE));
                    return (Poll::Ready(()), closes);
                }
            }
            if matches!(state, RunState::Done) {
                closes.append(end_poll(node, shared, &mut frame.take_recorded(), &PollOutcome::Ended, Stamp::NONE));
                return (Poll::Ready(()), closes);
            }
            // What building the state recorded is dropped, never delivered with the poll's batch.
            drop(frame.take_recorded());
            // A cancel before this point finds no waker; the check after the poll catches it.
            if matches!(state, RunState::Item(_) | RunState::Items(_)) {
                shared.set_waker(cx.waker());
            }
        } else if shared.is_cancelled() {
            stop(state);
            closes.append(protocol::lifecycle::finalize(node, shared, RunEnd::Finished));
            return (Poll::Ready(()), closes);
        }

        shared.begin_poll();
        let outcome: PollOutcome = poll_body(frame, node, typed, shared, equals.as_ref(), || match &mut *state {
            RunState::Sync(f) => Poll::Ready(Some(f())),
            RunState::Item(future) => future.as_mut().poll(cx).map(Some),
            RunState::Items(future) => future.as_mut().poll(cx).map(|()| None),
            RunState::Init | RunState::Started | RunState::Done => Poll::Ready(None),
        });
        let mut batch: Option<Batch> = frame.take_recorded();
        *polls = polls.saturating_add(1);
        let ended: bool = matches!(outcome, PollOutcome::Ended | PollOutcome::Panicked(_));
        if ended || *polls >= 2 || matches!(outcome, PollOutcome::Yielded) {
            typed.header.diag.under_way.store(true, Ordering::Release);
        }
        if ended {
            stop(state);
        }
        // Only this task writes the stamp, and `begin_poll` resets it before the next poll, so it
        // is read, not swapped out; nothing reads it once the run has ended.
        let stamp: Stamp = shared.stamp.load(Ordering::SeqCst);
        closes.append(end_poll(node, shared, &mut batch, &outcome, stamp));
        if ended {
            return (Poll::Ready(()), closes);
        }
        if shared.is_cancelled() {
            stop(state);
            closes.append(protocol::lifecycle::finalize(node, shared, RunEnd::Finished));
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
    shared: &Arc<RunControl>,
    batch: &mut Option<Batch>,
    outcome: &PollOutcome,
    stamp: Stamp,
) -> Tokens {
    // Borrowed, so a poll that recorded nothing moves no batch.
    let at_once: bool =
        matches!(outcome, PollOutcome::Ended) && !shared.first_done() && batch.as_ref().is_none_or(Batch::is_empty);
    if at_once && let Some(closes) = protocol::lifecycle::end_first_poll(node, shared, stamp) {
        return closes;
    }
    protocol::lifecycle::after_poll(node, shared, batch.take().unwrap_or_default(), outcome, stamp)
}

/// Polls a body once with `frame` current and the fast path paused, catching a panic, and publishes what the poll
/// produced, compared with `equals`; returns how the poll ended (spec §3.7 rule 2, §9.1, §11.4 step 4).
fn poll_body<K: NodeValue>(
    frame: &Frame,
    node: &NodeRef,
    typed: &Node<K>,
    shared: &RunControl,
    equals: Option<&Equals<K>>,
    poll: impl FnOnce() -> Polled<K>,
) -> PollOutcome {
    let host: bool = !typed.header.outputs().is_empty();
    context::entered(frame, || {
        // A host-node's emits are collected over the poll and publish at its end (spec §3.7 rule 2).
        // A derived host-node's emits are compared as they are made, a source host-node's at the land,
        // where a write from outside may have come before them (spec §3.7 rules 3, 4).
        let sink: Option<crate::engine::run::emit::Sink> = host.then(|| -> crate::engine::run::emit::Sink {
            let derived: bool = typed.header.kind == crate::engine::graph::header::Kind::Derived;
            crate::engine::run::emit::Sink::enter(derived.then(|| node.clone()))
        });
        let polled: Result<Polled<K>, PanicPayload> = {
            let _paused: crate::engine::exec::fast_path::FastPathPaused = crate::engine::exec::fast_path::pause();
            // A panic in the body ends the run and fails its node (spec §9.1).
            catch_unwind(AssertUnwindSafe(poll))
        };
        let emits: crate::engine::graph::outputs::Emits =
            sink.as_ref().map(crate::engine::run::emit::Sink::take).unwrap_or_default();
        drop(sink);
        let published = |own: Option<K>, emits: crate::engine::graph::outputs::Emits| -> Result<(), PanicPayload> {
            catch_unwind(AssertUnwindSafe(|| {
                if host {
                    typed.publish_host(shared, own, emits, equals)
                } else if let Some(own) = own {
                    typed.publish(shared, own, equals)
                }
            }))
        };
        match polled {
            Ok(Poll::Ready(Some(value))) => match published(Some(value), emits) {
                Ok(()) => PollOutcome::Ended,
                Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
            },
            Ok(Poll::Ready(None)) if emits.is_empty() => PollOutcome::Ended,
            Ok(Poll::Ready(None)) => match published(None, emits) {
                Ok(()) => PollOutcome::Ended,
                Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
            },
            // Emits of a poll that suspends publish at its end, as a later item of an async
            // body does, in the epochs the run serves then (spec §3.7 rule 2, §8).
            Ok(Poll::Pending) if !emits.is_empty() => match published(None, emits) {
                Ok(()) => PollOutcome::Suspended,
                Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
            },
            Ok(Poll::Pending) => {
                if shared.yielded.swap(false, Ordering::SeqCst) {
                    PollOutcome::Yielded
                } else {
                    PollOutcome::Suspended
                }
            }
            Err(panic) => PollOutcome::Panicked(panic_message(&*panic)),
        }
    })
}

impl<K: NodeValue> Node<K> {
    /// Runs a run of this node, whose body is synchronous, as a plain call in the fast path's loop, as
    /// `run_here` does; boxed only if the body turned out not synchronous and suspended (spec §11.4, step 4).
    pub(crate) fn run_plain(
        &self,
        node: &NodeRef,
        weak: WeakNodeRef,
        cx: &mut Context<'_>,
        kept: &mut Option<Arc<RunControl>>,
    ) -> Option<crate::engine::exec::fast_path::RunTask> {
        let header: &Header = &self.header;
        // Only an async source block waits for a run id of its own, and its body is never synchronous.
        debug_assert!(
            header.kind != crate::engine::graph::header::Kind::AsyncSource,
            "lithia: an async source ran as a plain call"
        );
        let frame: Frame = Frame::new(Target::Run(RunControl::for_run(kept.take(), weak, header, RunId::NONE)));
        let shared: &Arc<RunControl> = control(&frame);
        let (started, mut closes): (bool, Tokens) = protocol::lifecycle::start_run(node, shared);
        if started {
            // Taken after the start, so a run a keyed reclaim gated until now calls the new body; its comparator
            // comes with it.
            let (body, equals): (PlainBody<K>, Option<Equals<K>>) = {
                let code: MutexGuard<'_, BodyAndComparator<K>> = self.code.lock();
                let body: PlainBody<K> = match code.body.as_ref() {
                    Some(Body::Sync(f)) => Some(Ok(f.clone())),
                    Some(_) => Some(Err(())),
                    None => None,
                };
                let equals: Option<Equals<K>> = if matches!(body, Some(Ok(_))) { code.equals.clone() } else { None };
                (body, equals)
            };
            match body {
                Some(Ok(f)) => {
                    shared.begin_poll();
                    let outcome: PollOutcome =
                        poll_body(&frame, node, self, shared, equals.as_ref(), || Poll::Ready(Some(f())));
                    let mut batch: Option<Batch> = frame.take_recorded();
                    header.diag.under_way.store(true, Ordering::Release);
                    drop(f);
                    // Only this thread wrote it, during the call.
                    let stamp: Stamp = shared.stamp.load(Ordering::SeqCst);
                    closes.append(end_poll(node, shared, &mut batch, &outcome, stamp));
                }
                // Disposed meanwhile: the run ends with nothing.
                None => {
                    closes.append(end_poll(node, shared, &mut frame.take_recorded(), &PollOutcome::Ended, Stamp::NONE))
                }
                Some(Err(())) => {
                    // A body of another kind is polled as a future, given the run it has started.
                    crate::engine::exec::fast_path::close_later(closes);
                    let mut future: RunFuture<K> = RunFuture {
                        runtime: crate::engine::exec::fast_path::runtime_key(header),
                        frame: Some(frame),
                        state: RunState::Started,
                        equals: None,
                        polls: 0,
                    };
                    return match future.poll_with(cx, Some(node)) {
                        Poll::Ready(()) => {
                            *kept = future.ended_control();
                            None
                        }
                        Poll::Pending => Some(Box::pin(future)),
                    };
                }
            }
        }
        // Closed when the host's poll ends, after this node's references are gone (spec §10.1).
        crate::engine::exec::fast_path::close_later(closes);
        *kept = reusable(frame);
        None
    }
}

impl<K: NodeValue> Drop for RunFuture<K> {
    fn drop(&mut self) {
        if matches!(self.state, RunState::Done) {
            return;
        }
        // Dropped before finishing: the runtime shut down (spec §11.3).
        let state: RunState<K> = std::mem::replace(&mut self.state, RunState::Done);
        // A run not done still holds its frame: only an ended run leaves it.
        let shared: Option<&Arc<RunControl>> = self.frame.as_ref().map(control);
        let closes: Tokens = match shared.and_then(|shared: &Arc<RunControl>| Some((shared.node.upgrade()?, shared))) {
            Some((node, shared)) => protocol::lifecycle::abandon(&node, shared),
            None => Tokens::new(),
        };
        crate::engine::lifetime::drops::drop_later(state, None);
        closes.close();
    }
}

impl<K: NodeValue> Node<K> {
    /// Publishes an item of a host-node's `run`, its own value if it has one, compared with `equals`, and the outputs
    /// it emitted, unless the run was superseded, whose emits are discarded (spec §3.7 rule 2).
    pub(crate) fn publish_host(
        &self,
        run: &RunControl,
        own: Option<K>,
        emits: crate::engine::graph::outputs::Emits,
        equals: Option<&Equals<K>>,
    ) {
        let header: &Header = &self.header;
        let mut displaced: Displaced<K> = Displaced::default();
        let mut left: crate::engine::graph::outputs::DisplacedOutputs = Vec::new();
        let mut superseded: Option<crate::engine::graph::outputs::Emits> = None;
        {
            let _write: MutexGuard<'_, ()> = header.write.lock();
            if !run.is_cancelled() && header.runs.load(Ordering::SeqCst) == run.id() && !header.is_ghost() {
                let _ = self.land_item(own, emits, CommitOrigin::Item(run), equals, &mut displaced, &mut left);
            } else {
                displaced.discarded = own;
                superseded = Some(emits);
            }
        }
        if let Some(superseded) = superseded {
            crate::engine::lifetime::drops::drop_later(superseded, header.runtime.as_ref());
        }
        displaced.release(header.runtime.as_ref());
        crate::engine::graph::outputs::release(header.outputs(), left, header.runtime.as_ref());
    }

    /// Publishes an item of `run`, compared with `equals`, unless the run was superseded (spec §6.4, §7.3 item 4).
    pub(crate) fn publish(&self, run: &RunControl, value: K, equals: Option<&Equals<K>>) {
        let header: &Header = &self.header;
        let mut displaced: Displaced<K> = Displaced::default();
        {
            let _write: MutexGuard<'_, ()> = header.write.lock();
            // A node with no value is a ghost, which the check below finds first (spec §10.5).
            if !run.is_cancelled() && header.runs.load(Ordering::SeqCst) == run.id() && !header.is_ghost() {
                let _ = self.commit(None, value, CommitOrigin::Item(run), equals, &mut displaced);
            } else {
                displaced.discarded = Some(value);
            }
        }
        displaced.release(header.runtime.as_ref());
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::Readable;
    use crate::api::handle::{DerivedHandle, SourceHandle};
    use crate::api::options::{Options, Policies};
    use crate::api::site::{Site, SiteCounter};
    use crate::engine::graph::node::TypedNodeRef;
    use crate::engine::sync::Mutex;
    use crate::expand::capture::Captured;
    use crate::expand::create::{derived, node_ref, source};
    use crate::expand::options::DefaultComparator;

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SiteCounter = SiteCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "node", "", "", &HELD);

    /// A child of `parent` with the synchronous body `body`.
    fn child<R: Readable>(parent: &R, body: impl Fn() -> u32 + Send + Sync + 'static) -> DerivedHandle<u32> {
        derived(
            &SITE,
            &[node_ref(parent)],
            &Captured::default(),
            0,
            body,
            Options::new(Policies::new()),
            |_: DefaultComparator<u32>| None,
        )
    }

    #[test]
    fn a_plain_call_polls_a_body_found_not_synchronous_as_a_future() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("a runtime");
        runtime.block_on(async {
            let input: SourceHandle<u32> =
                source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
            let runs: Arc<Mutex<u32>> = Arc::new(Mutex::new(0));
            let counted: Arc<Mutex<u32>> = runs.clone();
            let first: DerivedHandle<u32> = child(&input, move || {
                let mut count: MutexGuard<'_, u32> = counted.lock();
                *count += 1;
                *count
            });
            let second: DerivedHandle<u32> = child(&first, || 0);
            crate::api::free::flush().await;
            // Its header still says synchronous, so `first`'s run hands it to the fast path, which
            // calls it plainly until it finds the body suspends.
            let node: &TypedNodeRef<u32> = second.node.typed().expect("a node of its own");
            assert!(node.header.sync_body);
            let body: AsyncFn<u32> = Arc::new(|| -> BoxFut<u32> {
                Box::pin(async {
                    tokio::task::yield_now().await;
                    7
                })
            });
            node.code.lock().body = Some(Body::Async(body));
            input.set(1);
            // A suspended run's item comes after `flush` returns; this waits for it.
            let mut items: crate::Changes<u32> = second.changes();
            while items.next().await.is_some_and(|item: crate::Ref<u32>| *item != 7) {}
            assert_eq!(*runs.lock(), 2, "`first` ran at creation and on the write");
            assert_eq!(*second.get(), 7, "the suspended body's item was published");
        });
    }

    #[test]
    fn a_frame_gives_back_its_runs_control_for_the_next_run_only_if_nothing_else_holds_it() {
        let scope: std::sync::Arc<crate::engine::graph::scope::Scope> = crate::engine::graph::scope::Scope::new();
        let fresh = || -> Arc<RunControl> {
            Arc::new(RunControl::new(std::sync::Weak::<Node<u32>>::new(), None, scope.clone(), RunId::NONE))
        };
        let control: Arc<RunControl> = fresh();
        let address: *const RunControl = Arc::as_ptr(&control);
        let back: Option<Arc<RunControl>> = reusable(Frame::new(Target::Run(control)));
        assert_eq!(
            back.map(|shared: Arc<RunControl>| Arc::as_ptr(&shared)),
            Some(address),
            "the sole holder gets it back"
        );
        let held: Arc<RunControl> = fresh();
        assert!(reusable(Frame::new(Target::Run(held.clone()))).is_none(), "a control another holds is not reused");
        assert!(reusable(Frame::new(Target::Scope(scope.clone()))).is_none(), "a scope's frame has no run");
    }
}
