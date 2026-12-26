// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A load's task: polls a value a node awaits, one task a load, and lands it, fails the node with it, or ends once a
//! later write, a rerun, or the end of the node or its runtime drops it (spec §3.6, §3.7, §8).

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::runtime::Handle;

use crate::Failure;
use crate::engine::context::{self, BatchTarget, Frame};
use crate::engine::diag;
use crate::engine::exec::fast_path::{self, RuntimeKey};
use crate::engine::exec::spawn::{RuntimeOrphan, spawn};
use crate::engine::graph::ids::{self, Stamp};
use crate::engine::graph::load::{Load, ValueOnceThere};
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scope::Scope;
use crate::engine::protocol::after_unlock::AfterUnlock;
use crate::engine::protocol::batch::{self, Batch};
use crate::engine::protocol::deliver::deliver_returning_guard_token;
use crate::engine::protocol::lifecycle::{PollOutcome, Polled, after_poll, load_ended};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{EmitCollector, PolledEmits, RunOfBody, Write, Written, write_value};
use crate::engine::run::future::{PanicPayload, panic_message, polled_as_a_host};

/// A load a body handed over, until its task starts: once the poll that emitted it has ended, or, where the body ran in
/// the call that made its node, once that body's run starts.
pub(crate) struct UnstartedLoad {
    pub(crate) load: Arc<Load>,
    /// The run of the body, as the emits in the value's own code name it.
    pub(crate) written_in: RunOfBody,
    pub(crate) value: ValueOnceThere,
}

/// The task of one load; it holds its node weakly, as a run's does (spec §10.1).
pub(crate) struct LoadTask {
    /// The runtime it runs on, for the fast path.
    runtime: RuntimeKey,
    node: WeakNodeRef,
    load: Arc<Load>,
    /// Entered around every poll: its target is the run that owns the load, or the scope `load` was called in.
    frame: Frame,
    /// The run of the body that emitted it; none for one brought from outside.
    written_in: Option<RunOfBody>,
    /// None once the task has ended.
    value: Option<ValueOnceThere>,
}

/// The tasks of those of `loads`, which a poll of `run` handed over, that `node` still awaits; the others drop here.
pub(crate) fn tasks_of(node: &NodeRef, run: &Arc<RunControl>, loads: Vec<UnstartedLoad>) -> Vec<LoadTask> {
    let mut tasks: Vec<LoadTask> = Vec::with_capacity(loads.len());
    for UnstartedLoad { load, written_in, value } in loads {
        let write: Write<'_> = Write { run: Some(run), arrived: Some(&load), output: load.output };
        if write.lands(node.as_node()) {
            tasks.push(LoadTask {
                runtime: fast_path::runtime_key(node.identity().runtime()),
                node: Arc::downgrade(node),
                load,
                frame: Frame::new(BatchTarget::Run(run.clone())),
                written_in: Some(written_in),
                value: Some(value),
            });
        }
    }
    tasks
}

/// Starts `tasks`, loads of a run of `node`, on the node's runtime.
pub(crate) fn start_tasks(node: &NodeRef, tasks: Vec<LoadTask>) {
    for task in tasks {
        spawn(node.identity().runtime(), task, RuntimeOrphan::Drop);
    }
}

/// Starts the task of `load`, brought to `node` from outside in `scope`, on `runtime`.
pub(crate) fn start_from_outside(
    node: &NodeRef,
    load: Arc<Load>,
    value: ValueOnceThere,
    scope: Arc<Scope>,
    runtime: Option<Handle>,
) {
    let task: LoadTask = LoadTask {
        runtime: fast_path::runtime_key(runtime.as_ref()),
        node: Arc::downgrade(node),
        load,
        frame: Frame::new(BatchTarget::Scope(scope)),
        written_in: None,
        value: Some(value),
    };
    spawn(runtime.as_ref(), task, RuntimeOrphan::Drop);
}

/// What a poll of a load found.
enum LoadPoll {
    Pending,
    /// It has ended: what it wrote, or nothing where the node awaited it no more.
    Ended(Option<Written>),
}

impl LoadTask {
    /// The load, as its node and its run hold it.
    pub(crate) fn load(&self) -> Arc<Load> {
        self.load.clone()
    }

    /// The load, as what it gives is written to `node`.
    fn write(&self) -> Write<'_> {
        Write { run: self.run().map(Arc::as_ref), arrived: Some(&self.load), output: self.load.output }
    }

    /// The run that owns the load; none for one brought from outside.
    fn run(&self) -> Option<&Arc<RunControl>> {
        match &self.frame.target {
            BatchTarget::Run(run) => Some(run),
            BatchTarget::Scope(_) => None,
        }
    }

    /// Fails the node the load is for with a panic's `message`, if it still awaits the load.
    fn fail(&self, node: &NodeRef, message: String) -> Option<Written> {
        let site: &'static crate::Site = node.identity().site;
        self.write().fail(node.as_node(), Failure::new(message.clone(), *site)).then(|| {
            diag::run_panicked(site, &message);
            Written::state_alone()
        })
    }

    /// Lands `value`, or ends the wait where the load gave none.
    fn land(&self, node: &NodeRef, value: Option<crate::engine::graph::outputs::AnyValue>) -> Option<Written> {
        let Some(value) = value else {
            self.write().end_without_value(node.as_node());
            return Some(Written::state_alone());
        };
        // The value's comparator is the user's code, whose panic fails the node as the load's own does.
        match catch_unwind(AssertUnwindSafe(|| write_value(node, &self.write(), value, None))) {
            Ok(written) => written,
            Err(panic) => self.fail(node, panic_message(&*panic)),
        }
    }

    /// Polls the load once under its frame, and writes what it gave.
    fn poll_value(&mut self, node: &NodeRef, cx: &mut Context<'_>) -> (LoadPoll, PolledEmits) {
        let Some(mut value) = self.value.take() else { return (LoadPoll::Ended(None), PolledEmits::default()) };
        let polled: (LoadPoll, PolledEmits) = context::entered(&self.frame, || {
            // An emit in the value's own code is a write of the body's run, which goes on in this task (spec §3.6).
            let sink: Option<EmitCollector> =
                self.run().zip(self.written_in).map(|(run, written_in): (&Arc<RunControl>, RunOfBody)| {
                    EmitCollector::run(node.clone(), run.clone(), written_in, None)
                });
            let polled: Result<Poll<Option<_>>, PanicPayload> = {
                let _paused: fast_path::FastPathPaused = fast_path::pause();
                catch_unwind(AssertUnwindSafe(|| value.as_mut().poll(cx)))
            };
            let emits: PolledEmits = sink.map(EmitCollector::finish).unwrap_or_default();
            let polled: LoadPoll = match polled {
                Ok(Poll::Pending) => LoadPoll::Pending,
                Ok(Poll::Ready(value)) => LoadPoll::Ended(self.land(node, value)),
                Err(panic) => LoadPoll::Ended(self.fail(node, panic_message(&*panic))),
            };
            self.record(node, &polled);
            (polled, emits)
        });
        if matches!(polled.0, LoadPoll::Pending) {
            self.value = Some(value);
        }
        polled
    }

    /// Records what a load brought from outside wrote in its frame's batch, as a write is; a run's is an item of the run.
    fn record(&self, node: &NodeRef, polled: &LoadPoll) {
        if let (None, LoadPoll::Ended(Some(written))) = (self.run(), polled) {
            let stamp: Stamp = written.landed.unwrap_or(Stamp::NONE);
            batch::record_write(node, stamp, written.sub_nodes(self.load.output));
        }
    }

    /// Delivers what a poll wrote and recorded, and starts the loads it handed over in turn; tokens for the caller to
    /// close once it holds no strong reference to the node.
    fn deliver(&self, node: &NodeRef, polled: &LoadPoll, emits: PolledEmits, since: Stamp) -> PropagationWindowTokens {
        let batch: Batch = self.frame.take_batch();
        let run: &Arc<RunControl> = match &self.frame.target {
            BatchTarget::Scope(scope) => return deliver_returning_guard_token(batch, scope),
            BatchTarget::Run(run) => run,
        };
        let landed: Stamp = match polled {
            LoadPoll::Ended(Some(written)) => written.landed.unwrap_or(Stamp::NONE),
            _ => Stamp::NONE,
        };
        let tasks: Vec<LoadTask> = tasks_of(node, run, emits.loads);
        let polled: Polled = Polled {
            batch,
            outcome: PollOutcome::Suspended { emitted: false },
            newest: emits.newest.max(landed),
            since,
            loads: tasks.iter().map(LoadTask::load).collect(),
        };
        let closes: PropagationWindowTokens = after_poll(node, run, polled, &mut AfterUnlock::default());
        start_tasks(node, tasks);
        closes
    }

    /// The load has ended: its run too, if it was the last it waited for.
    fn end(&self, node: &NodeRef) -> PropagationWindowTokens {
        // One whose run was superseded is still in place: the node goes on showing what it did, until the next run
        // decides (spec §7.6).
        let this_one = |awaited: &Load| -> bool { std::ptr::eq(awaited, Arc::as_ptr(&self.load)) };
        let _: Option<Arc<Load>> = node.visible_state_of(self.load.output).drop_load(this_one);
        crate::testing::progress::bump();
        self.run().map_or_else(PropagationWindowTokens::new, |run: &Arc<RunControl>| {
            load_ended(node, run, &self.load, &mut AfterUnlock::default())
        })
    }

    fn poll_load(&mut self, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        // Before the check below, so a write that drops the load after it finds a waker.
        self.load.set_waker(cx.waker());
        let Some(node) = self.node.upgrade() else {
            self.value = None;
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        if !self.write().lands(node.as_node()) {
            self.value = None;
            return (Poll::Ready(()), self.end(&node));
        }
        let since: Stamp = ids::now();
        let (polled, emits): (LoadPoll, PolledEmits) = self.poll_value(&node, cx);
        let mut closes: PropagationWindowTokens = self.deliver(&node, &polled, emits, since);
        if matches!(polled, LoadPoll::Pending) {
            return (Poll::Pending, closes);
        }
        closes.append(self.end(&node));
        (Poll::Ready(()), closes)
    }
}

impl Future for LoadTask {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this: &mut LoadTask = self.get_mut();
        polled_as_a_host(this.runtime, cx, |cx: &mut Context<'_>| this.poll_load(cx))
    }
}

impl Drop for LoadTask {
    fn drop(&mut self) {
        let Some(value) = self.value.take() else { return };
        // Dropped before it ended: its runtime shut down (spec §11.3).
        let mut closes: PropagationWindowTokens = PropagationWindowTokens::new();
        if let Some(node) = self.node.upgrade() {
            let since: Stamp = ids::now();
            let polled: LoadPoll = LoadPoll::Ended(self.fail(&node, "runtime shut down".to_string()));
            context::entered(&self.frame, || self.record(&node, &polled));
            closes.append(self.deliver(&node, &polled, PolledEmits::default(), since));
            closes.append(self.end(&node));
        }
        crate::engine::lifetime::drops::drop_later(value, None);
        closes.close();
    }
}
