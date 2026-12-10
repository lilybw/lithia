// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run future: starts a run, polls its body under its frame, publishes items and ends it (spec §8).

use super::*;

/// A panic's payload, as `catch_unwind` returns it.
pub(crate) type PanicPayload = Box<dyn Any + Send>;

/// One poll of a body: an item, the end of a generator, or not yet.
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
    pub(super) runtime: crate::exec::fast_path::RuntimeKey,
    /// Entered around every poll, so no poll clones the run's control; its target holds it. None
    /// once the run has ended and left its control to the next run.
    pub(super) frame: Option<Frame>,
    pub(super) state: RunState<K>,
    pub(super) polls: u32,
}

/// The control of the run `frame` belongs to.
fn control(frame: &Frame) -> &Arc<RunControl> {
    match &frame.target {
        Target::Run(shared) => shared,
        Target::Scope(_) => unreachable!("lithia: a run's frame targets its run"),
    }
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

/// Builds the run's state from the node's body.
fn prepare<K: NodeValue>(node: &Node<K>, shared: &Arc<RunControl>) -> RunState<K> {
    let mut body: MutexGuard<'_, BodySlot<K>> = node.body.lock();
    let yielder = || Yielder { shared: shared.clone(), item: std::marker::PhantomData };
    match body.as_ref() {
        Some(Body::Sync(f)) => return RunState::Sync(f.clone()),
        // The bodies' futures are boxed already; their output is mapped as they are polled.
        Some(Body::Async(f)) => {
            let f: AsyncFn<K> = f.clone();
            drop(body);
            return RunState::Item(f());
        }
        Some(Body::Gen(f)) => {
            let f: GenFn<K> = f.clone();
            drop(body);
            return RunState::Items(f(yielder()));
        }
        _ => {}
    }
    match body.take() {
        Some(Body::Once(future)) => RunState::Item(future),
        Some(Body::OnceGen(start)) => {
            drop(body);
            RunState::Items(start(yielder()))
        }
        _ => RunState::Done,
    }
}

impl<K: NodeValue> RunFuture<K> {
    /// A run of the node `node` refers to, made with that node's header and the control `kept` an
    /// ended run left, if any; the run takes `node` over.
    pub(crate) fn new(node: WeakNodeRef, header: &Header, kept: Option<Arc<RunControl>>) -> RunFuture<K> {
        let expected: RunId = if header.kind == crate::graph::node::Kind::AsyncSource {
            header.block_run.load(Ordering::SeqCst)
        } else {
            RunId::NONE
        };
        let shared: Arc<RunControl> = RunControl::for_run(kept, node, header, expected);
        RunFuture {
            runtime: crate::exec::fast_path::runtime_key(header),
            frame: Some(Frame::new(Target::Run(shared))),
            state: RunState::Init,
            polls: 0,
        }
    }

    /// The control of the ended run, reset for the next one, if nothing else holds it (spec §7.3 item 4).
    pub(crate) fn ended_control(&mut self) -> Option<Arc<RunControl>> {
        if !matches!(self.state, RunState::Done) {
            return None;
        }
        let mut shared: Arc<RunControl> = self.frame.take()?.into_run()?;
        // Otherwise it drops here, as it would with the run, since it serves no other.
        let reusable: bool = Arc::get_mut(&mut shared).is_some_and(RunControl::reset);
        reusable.then_some(shared)
    }

    /// Polls the run once; `held`, a strong reference to its node that the caller holds across the
    /// poll, spares it an upgrade (spec §10.1).
    pub(crate) fn poll_with(&mut self, cx: &mut Context<'_>, held: Option<&NodeRef>) -> Poll<()> {
        // The poll's deferred drops are queued together when it ends (spec §10.3).
        let _drops: crate::lifetime::drops::DropBatch = crate::lifetime::drops::gather();
        // A run task runs the ready runs its step hands it next (spec §11.4, step 4); a run it
        // polls that way opens nothing of its own.
        let open: Option<crate::exec::fast_path::Open> = crate::exec::fast_path::open(self.runtime);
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
            None => crate::exec::fast_path::close_later(closes),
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
        let RunFuture { frame, state, polls, .. } = self;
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
        if matches!(state, RunState::Init) {
            let (started, pending): (bool, Tokens) = protocol::start_run(node, shared);
            closes.append(pending);
            if !started {
                stop(state);
                return (Poll::Ready(()), closes);
            }
            let prepared: Result<RunState<K>, PanicPayload> =
                context::entered(frame, || catch_unwind(AssertUnwindSafe(|| prepare(typed, shared))));
            match prepared {
                Ok(prepared) => *state = prepared,
                Err(panic) => {
                    let batch: Batch = frame.take_batch();
                    let outcome: Outcome = Outcome::Panicked(panic_message(&*panic));
                    stop(state);
                    closes.append(protocol::after_poll(node, shared, batch, &outcome, Stamp::NONE));
                    return (Poll::Ready(()), closes);
                }
            }
            if matches!(state, RunState::Done) {
                closes.append(end_poll(node, shared, frame.take_recorded(), &Outcome::Ended, Stamp::NONE));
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
            closes.append(protocol::finalize(node, shared, End::Finished));
            return (Poll::Ready(()), closes);
        }

        shared.begin_poll();
        let host: bool = !typed.outputs.is_empty();
        let outcome: Outcome = context::entered(frame, || {
            // A host-node's emits are collected over the poll and publish at its end (spec §3.7 rule 2).
            // A derived host-node's emits are compared as they are made, a source host-node's at the land,
            // where a write from outside may have come before them (spec §3.7 rules 3, 4).
            let sink: Option<crate::graph::outputs::Sink> = host.then(|| -> crate::graph::outputs::Sink {
                let derived: bool = typed.header.kind == crate::graph::node::Kind::Derived;
                crate::graph::outputs::Sink::enter(derived.then(|| node.clone()))
            });
            let polled: Result<Polled<K>, PanicPayload> = {
                let _paused: crate::exec::fast_path::Paused = crate::exec::fast_path::pause();
                // A panic in the body ends the run and fails its node (spec §9.1).
                catch_unwind(AssertUnwindSafe(|| match &mut *state {
                    RunState::Sync(f) => Poll::Ready(Some(f())),
                    RunState::Item(future) => future.as_mut().poll(cx).map(Some),
                    RunState::Items(future) => future.as_mut().poll(cx).map(|()| None),
                    RunState::Init | RunState::Done => Poll::Ready(None),
                }))
            };
            let emits: crate::graph::outputs::Emits =
                sink.as_ref().map(crate::graph::outputs::Sink::take).unwrap_or_default();
            drop(sink);
            let published = |own: Option<K>, emits: crate::graph::outputs::Emits| -> Result<(), PanicPayload> {
                catch_unwind(AssertUnwindSafe(|| {
                    if host {
                        typed.publish_host(shared, own, emits)
                    } else if let Some(own) = own {
                        typed.publish(shared, own)
                    }
                }))
            };
            match polled {
                Ok(Poll::Ready(Some(value))) => match published(Some(value), emits) {
                    Ok(()) => Outcome::Ended,
                    Err(panic) => Outcome::Panicked(panic_message(&*panic)),
                },
                Ok(Poll::Ready(None)) if emits.is_empty() => Outcome::Ended,
                Ok(Poll::Ready(None)) => match published(None, emits) {
                    Ok(()) => Outcome::Ended,
                    Err(panic) => Outcome::Panicked(panic_message(&*panic)),
                },
                // Emits of a poll that suspends publish at its end, as a later item of an async
                // body does, in the epochs the run serves then (spec §3.7 rule 2, §8).
                Ok(Poll::Pending) if !emits.is_empty() => match published(None, emits) {
                    Ok(()) => Outcome::Suspended,
                    Err(panic) => Outcome::Panicked(panic_message(&*panic)),
                },
                Ok(Poll::Pending) => {
                    if shared.yielded.swap(false, Ordering::SeqCst) {
                        Outcome::Yielded
                    } else {
                        Outcome::Suspended
                    }
                }
                Err(panic) => Outcome::Panicked(panic_message(&*panic)),
            }
        });
        let batch: Option<Batch> = frame.take_recorded();
        *polls = polls.saturating_add(1);
        let ended: bool = matches!(outcome, Outcome::Ended | Outcome::Panicked(_));
        if ended || *polls >= 2 || matches!(outcome, Outcome::Yielded) {
            typed.header.diag.under_way.store(true, Ordering::Release);
        }
        if ended {
            stop(state);
        }
        // Only this task writes the stamp, and `begin_poll` resets it before the next poll, so it
        // is read, not swapped out; nothing reads it once the run has ended.
        let stamp: Stamp = shared.stamp.load(Ordering::SeqCst);
        closes.append(end_poll(node, shared, batch, &outcome, stamp));
        if ended {
            return (Poll::Ready(()), closes);
        }
        if shared.is_cancelled() {
            stop(state);
            closes.append(protocol::finalize(node, shared, End::Finished));
            return (Poll::Ready(()), closes);
        }
        (Poll::Pending, closes)
    }
}

/// Delivers a poll's batch and releases or ends its run; a first poll that ended with nothing to
/// deliver does all of it in one lock section (spec §7.3 items 1–2).
fn end_poll(node: &NodeRef, shared: &Arc<RunControl>, batch: Option<Batch>, outcome: &Outcome, stamp: Stamp) -> Tokens {
    let at_once: bool =
        matches!(outcome, Outcome::Ended) && !shared.first_done() && batch.as_ref().is_none_or(Batch::is_empty);
    if at_once && let Some(closes) = protocol::end_first_poll(node, shared, stamp) {
        return closes;
    }
    protocol::after_poll(node, shared, batch.unwrap_or_default(), outcome, stamp)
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
            Some((node, shared)) => protocol::abandon(&node, shared),
            None => Tokens::new(),
        };
        crate::lifetime::drops::drop_later(state, None);
        closes.close();
    }
}

impl<K: NodeValue> Node<K> {
    /// Publishes an item of a host-node's `run`, its own value if it has one and the outputs it
    /// emitted, unless the run was superseded, whose emits are discarded (spec §3.7 rule 2).
    pub(crate) fn publish_host(&self, run: &RunControl, own: Option<K>, emits: crate::graph::outputs::Emits) {
        let header: &Header = &self.header;
        let mut displaced: Displaced<K> = Displaced::default();
        let mut left: crate::graph::outputs::Displaced = Vec::new();
        let mut superseded: Option<crate::graph::outputs::Emits> = None;
        {
            let _write: MutexGuard<'_, ()> = header.write.lock();
            if !run.is_cancelled() && header.runs.load(Ordering::SeqCst) == run.id() && !header.is_ghost() {
                let _ = self.land_item(own, emits, Commit::Item(run), &mut displaced, &mut left);
            } else {
                displaced.discarded = own;
                superseded = Some(emits);
            }
        }
        if let Some(superseded) = superseded {
            crate::lifetime::drops::drop_later(superseded, header.runtime.as_ref());
        }
        displaced.release(header.runtime.as_ref());
        crate::graph::outputs::release(&self.outputs, left, header.runtime.as_ref());
    }

    /// Publishes an item of `run`, unless the run was superseded (spec §6.4, §7.3 item 4).
    pub(crate) fn publish(&self, run: &RunControl, value: K) {
        let header: &Header = &self.header;
        let mut displaced: Displaced<K> = Displaced::default();
        {
            let _write: MutexGuard<'_, ()> = header.write.lock();
            // A node with no value is a ghost, which the check below finds first (spec §10.5).
            if !run.is_cancelled() && header.runs.load(Ordering::SeqCst) == run.id() && !header.is_ghost() {
                let _ = self.commit(None, value, Commit::Item(run), &mut displaced);
            } else {
                displaced.discarded = Some(value);
            }
        }
        displaced.release(header.runtime.as_ref());
    }
}
