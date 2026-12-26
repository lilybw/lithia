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
use crate::engine::graph::ids::{self, Stamp, WriterId};
use crate::engine::graph::load::{Load, TaskTakenIn, ValueOnceThere};
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::AnyValue;
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scope::{HoldsNodesForNow, Scope};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::protocol::batch::{self, Batch};
use crate::engine::protocol::deliver::{OwnItem, ServedPropagationWindows, deliver_for_load, served_by};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{EmitCollector, PolledEmits, RunOfBody, Write, Written, WrittenBy, write_value};
use crate::engine::run::future::{PanicPayload, panic_message, polled_as_a_host};

/// Where a load was made: what it writes, and the value it gives, land in child windows of the ones its run served then,
/// with the writers of their chains, so that a loop through a load is cut as any other (spec §7.4).
pub(crate) struct LoadOrigin {
    /// The run that emitted it, in whose name its future creates and writes; none for one brought by `load`.
    pub(crate) run: Option<Arc<RunControl>>,
    pub(crate) scope: Arc<Scope>,
    /// The windows its run served, each with the writers of its chain; none outside every run.
    pub(crate) windows: ServedPropagationWindows,
    /// Whose write a write of its future is, and of the value of one brought by `load`: the node of the run it was made
    /// in.
    pub(crate) writer: Option<WriterId>,
}

impl LoadOrigin {
    /// That of the loads `run` of `node` emitted, while `run` is in flight.
    fn of_an_emit(node: &NodeRef, run: &Arc<RunControl>) -> LoadOrigin {
        let windows: ServedPropagationWindows = served_by(run).map(|(_, served)| served).unwrap_or_default();
        LoadOrigin { run: Some(run.clone()), scope: run.scope(), windows, writer: Some(node.identity().writer) }
    }

    /// That of a load brought to a node by `load`, called here: in a run, in the future of another load, or outside every
    /// run, where nothing wrote before it.
    pub(crate) fn of_a_load_made_here() -> Arc<LoadOrigin> {
        let target: Option<BatchTarget> =
            context::with_frame(|frame: Option<&Frame>| frame.map(|frame: &Frame| frame.target.clone()));
        let (scope, windows, writer): (Arc<Scope>, ServedPropagationWindows, Option<WriterId>) = match target {
            Some(BatchTarget::Run(run)) => match served_by(&run) {
                Some((node, served)) => (run.scope(), served, Some(node.identity().writer)),
                None => (run.scope(), ServedPropagationWindows::new(), None),
            },
            Some(BatchTarget::Load(origin)) => (origin.scope.clone(), origin.windows.clone(), origin.writer),
            Some(BatchTarget::Scope(scope)) => (scope, ServedPropagationWindows::new(), None),
            None => (context::current_scope(), ServedPropagationWindows::new(), None),
        };
        Arc::new(LoadOrigin { run: None, scope, windows, writer })
    }
}

/// A load a body handed over, until it has a task: once the poll that emitted it has ended, or, where the body ran in
/// the call that made its node, once that body's run starts.
pub(crate) struct UnstartedLoad {
    // First, so that it drops before the load does.
    pub(crate) value: ValueOnceThere,
    pub(crate) load: Arc<Load>,
    /// The run of the body, as the emits in the value's own code name it.
    pub(crate) written_in: RunOfBody,
}

/// The task of one load; it holds its node weakly, as a run's does (spec §10.1).
pub(crate) struct LoadTask {
    /// The runtime it runs on, for the fast path.
    runtime: RuntimeKey,
    node: WeakNodeRef,
    load: Arc<Load>,
    /// Entered around every poll; its target is where the load was made.
    frame: Frame,
    /// The run of the body that emitted it; none for one brought from outside.
    written_in: Option<RunOfBody>,
    /// None once the task has ended.
    value: Option<ValueOnceThere>,
}

/// The tasks of `loads`, which a poll of `run` handed over, made while the run is in flight, to start once what the poll
/// did is delivered.
pub(crate) fn tasks_of(node: &NodeRef, run: &Arc<RunControl>, loads: Vec<UnstartedLoad>) -> Vec<LoadTask> {
    if loads.is_empty() {
        return Vec::new();
    }
    let origin: Arc<LoadOrigin> = Arc::new(LoadOrigin::of_an_emit(node, run));
    tasks_from(node, &origin, loads)
}

fn tasks_from(node: &NodeRef, origin: &Arc<LoadOrigin>, loads: Vec<UnstartedLoad>) -> Vec<LoadTask> {
    let task = |UnstartedLoad { load, written_in, value }: UnstartedLoad| LoadTask {
        runtime: fast_path::runtime_key(node.identity().runtime()),
        node: Arc::downgrade(node),
        load,
        frame: Frame::new(BatchTarget::Load(origin.clone())),
        written_in: Some(written_in),
        value: Some(value),
    };
    loads.into_iter().map(task).collect()
}

/// Starts `tasks`, loads a run of `node` emitted, on the node's runtime: each that is under way, while one that waits for
/// another is kept with it, and one dropped since drops here, with no lock held.
pub(crate) fn start_tasks(node: &NodeRef, tasks: Vec<LoadTask>) {
    for task in tasks {
        let output: Option<u32> = task.load.output;
        match node.visible_state_of(output).takes_in(Box::new(task)) {
            TaskTakenIn::Starts(task) => spawn(node.identity().runtime(), task, RuntimeOrphan::Drop),
            TaskTakenIn::Waits => {}
            TaskTakenIn::Dropped(task) => drop(task),
        }
    }
}

/// Starts the task of `load`, brought to `node` by `load` where `origin` says, on `runtime`.
pub(crate) fn start_from_outside(
    node: &NodeRef,
    load: Arc<Load>,
    value: ValueOnceThere,
    origin: Arc<LoadOrigin>,
    runtime: Option<Handle>,
) {
    let task: LoadTask = LoadTask {
        runtime: fast_path::runtime_key(runtime.as_ref()),
        node: Arc::downgrade(node),
        load,
        frame: Frame::new(BatchTarget::Load(origin)),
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
    /// The load, as its node holds it.
    pub(crate) fn load(&self) -> &Arc<Load> {
        &self.load
    }

    /// Whether it is `load`'s.
    pub(crate) fn is_of(&self, load: &Arc<Load>) -> bool {
        Arc::ptr_eq(&self.load, load)
    }

    /// The load, as what it gives is written to its node.
    fn write(&self) -> Write<'_> {
        Write { by: WrittenBy::Load(&self.load), output: self.load.output }
    }

    fn origin(&self) -> &Arc<LoadOrigin> {
        match &self.frame.target {
            BatchTarget::Load(origin) => origin,
            _ => unreachable!("lithia: a load's frame targets where it was made"),
        }
    }

    /// Fails the node the load is for with a panic's `message`, if it still awaits the load.
    fn fail(&self, node: &NodeRef, message: String) -> Option<Written> {
        let site: &'static crate::Site = node.identity().site;
        let failed: Option<Written> =
            self.write().ends_without_value(node.as_node(), Some(Failure::new(message.clone(), *site)));
        if failed.is_some() {
            diag::run_panicked(site, &message);
        }
        failed
    }

    /// Lands `value`, or ends the wait where the load gave none.
    fn land(&self, node: &NodeRef, value: Option<AnyValue>) -> Option<Written> {
        let Some(value) = value else { return self.write().ends_without_value(node.as_node(), None) };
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
            // An emit in the value's own code to what the load is for is an item of the load, and any other a write of the
            // body's run, which goes on in this task (spec §3.6).
            let run: Option<&Arc<RunControl>> = self.origin().run.as_ref();
            let sink: Option<EmitCollector> =
                run.zip(self.written_in).map(|(run, written_in): (&Arc<RunControl>, RunOfBody)| {
                    EmitCollector::load(node.clone(), run.clone(), written_in, self.load.clone())
                });
            let polled: Result<Poll<Option<AnyValue>>, PanicPayload> = {
                let _paused: fast_path::FastPathPaused = fast_path::pause();
                catch_unwind(AssertUnwindSafe(|| value.as_mut().poll(cx)))
            };
            let emits: PolledEmits = sink.map(EmitCollector::finish).unwrap_or_default();
            let polled: LoadPoll = match polled {
                Ok(Poll::Pending) => LoadPoll::Pending,
                Ok(Poll::Ready(value)) => LoadPoll::Ended(self.land(node, value)),
                Err(panic) => LoadPoll::Ended(self.fail(node, panic_message(&*panic))),
            };
            (polled, emits)
        });
        if matches!(polled.0, LoadPoll::Pending) {
            self.value = Some(value);
        }
        polled
    }

    /// Delivers what a poll that began at `since` wrote and recorded, then starts the loads it handed over in turn, and
    /// the one that waited for this one; tokens for the caller to close once it holds no strong reference to the node.
    fn deliver(&self, node: &NodeRef, polled: LoadPoll, emits: PolledEmits, since: Stamp) -> PropagationWindowTokens {
        let written: Option<Written> = match polled {
            LoadPoll::Ended(written) => written,
            LoadPoll::Pending => None,
        };
        let origin: &Arc<LoadOrigin> = self.origin();
        // The body may have ended, so nothing else shows the `Pending` of what this poll handed a load (spec §7.6).
        for UnstartedLoad { load, .. } in &emits.loads {
            let visible: &VisibleState = node.visible_state_of(load.output);
            if visible.awaits(load) {
                visible.show_pending();
            }
        }
        let closes: PropagationWindowTokens = if origin.run.is_some() {
            // What it gave is an item of its body's, which makes nobody a writer; its emits are too (spec §7.4).
            let item: Option<OwnItem<'_>> = (written.is_some() || emits.emitted).then(|| {
                if node.stabilize().is_some() {
                    node.wake_state_streams();
                }
                let landed: Stamp = written.as_ref().and_then(|written: &Written| written.landed).unwrap_or_default();
                // The newest of the stabilized: the node's run may have stabilized what this poll changed.
                let stamp: Stamp = landed.max(emits.newest).max(node.stabilized_stamp());
                OwnItem { node, stamp, since }
            });
            deliver_for_load(origin, self.frame.take_batch(), item)
        } else {
            if let Some(written) = &written {
                let landed: Stamp = written.landed.unwrap_or_default();
                context::entered(&self.frame, || {
                    batch::record_write(node, landed, written.sub_nodes(self.load.output));
                });
            }
            let batch: Batch = self.frame.take_batch();
            deliver_for_load(origin, batch, None)
        };
        start_tasks(node, tasks_from(node, origin, emits.loads));
        let next: Option<Box<LoadTask>> = written.and_then(|written: Written| written.next);
        for next in emits.next.into_iter().chain(next.map(|task: Box<LoadTask>| *task)) {
            spawn(node.identity().runtime(), next, RuntimeOrphan::Drop);
        }
        closes
    }

    fn poll_load(&mut self, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        // Before the check below, so a write that drops the load after it finds a waker.
        self.load.set_waker(cx.waker());
        let _node_held: HoldsNodesForNow = HoldsNodesForNow::of(&self.origin().scope);
        let Some(node) = self.node.upgrade().filter(|node: &NodeRef| self.write().lands(node.as_node())) else {
            self.value = None;
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let _landing: diag::LoadLanding<'_> = diag::LoadLanding::new(node.diagnostics());
        let since: Stamp = ids::now();
        let (polled, emits): (LoadPoll, PolledEmits) = self.poll_value(&node, cx);
        let goes_on: Poll<()> = if matches!(polled, LoadPoll::Pending) { Poll::Pending } else { Poll::Ready(()) };
        (goes_on, self.deliver(&node, polled, emits, since))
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
        // Dropped before it ended: a later write dropped its load, or its runtime shut down (spec §11.3).
        let mut closes: PropagationWindowTokens = PropagationWindowTokens::new();
        if let Some(node) = self.node.upgrade()
            && self.write().lands(node.as_node())
        {
            let _landing: diag::LoadLanding<'_> = diag::LoadLanding::new(node.diagnostics());
            let since: Stamp = ids::now();
            let failed: LoadPoll = LoadPoll::Ended(self.fail(&node, "runtime shut down".to_string()));
            closes.append(self.deliver(&node, failed, PolledEmits::default(), since));
        }
        crate::engine::lifetime::drops::drop_later(value, None);
        closes.close();
    }
}
