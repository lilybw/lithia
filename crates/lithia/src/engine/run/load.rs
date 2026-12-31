// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A load's task: polls a value a node awaits, one task a load, and lands it, fails the node with it, or ends once a
//! later write, a rerun, or the end of the node or its runtime drops it (spec §3.6, §3.7, §8).

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use tokio::runtime::{EnterGuard, Handle};

use crate::engine::context::{self, BatchTarget, Frame};
use crate::engine::diag;
use crate::engine::exec::fast_path::{self, RuntimeKey};
use crate::engine::exec::spawn::{RuntimeOrphan, spawn};
use crate::engine::graph::ids::{self, RunId, Stamp, WriterId};
use crate::engine::graph::keyed::LastGiven;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::load::{Load, TaskTakenIn, ValueOnceThere};
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::AnyValue;
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindowTokens};
use crate::engine::graph::scope::{HoldsNodesForNow, Scope};
use crate::engine::graph::sets::WriterSet;
use crate::engine::lifetime::{ending, last_item};
use crate::engine::protocol::after_unlock::{AfterUnlock, drain_returning_tokens};
use crate::engine::protocol::batch::{self, Batch};
use crate::engine::protocol::deliver::{
    OwnItem, ServedPropagationWindows, child_windows, deliver_into, deliver_returning_guard_token, served_by,
    windows_of_a_poll,
};
use crate::engine::protocol::first_poll::{HeldWindows, first_poll_is_due_no_more};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{EmitCollector, PolledEmits, RunOfBody, Write, Written, WrittenBy, write_value};
use crate::engine::run::future::{PanicPayload, panic_message, polled_as_a_host};
use crate::engine::run::limit::TimeForLastEmission;
use crate::testing::run_tasks::RunTaskReference;
use crate::{Failure, Site};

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

impl UnstartedLoad {
    /// That of `value` for the own value of a node being made at `site`.
    pub(crate) fn of_a_new_node(site: &'static Site, value: ValueOnceThere) -> UnstartedLoad {
        UnstartedLoad { value, load: Load::new(None), written_in: RunOfBody::that_makes_a_node(site) }
    }

    /// What it gives, and which output, as a keyed node notes it (spec §4.7).
    pub(crate) fn given(&self) -> (Option<u32>, LastGiven) {
        (self.load.output, LastGiven::Load(self.written_in.expression))
    }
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
    /// Whether its first poll has ended, which the windows its output holds wait for (spec §3.6).
    polled_once: bool,
    time: TimeForLastEmission,
}

/// What the loads a poll handed over came to.
#[derive(Default)]
pub(crate) struct HandedOver {
    /// The tasks of those under way, to start once what the poll did is delivered.
    pub(crate) tasks: Vec<LoadTask>,
    /// The windows they are first polled in, none where the poll handed none over.
    pub(crate) windows: ServedPropagationWindows,
    /// Windows for the poll to let go of once it is delivered: the output awaited no first poll any more.
    pub(crate) held: HeldWindows,
    /// A token of each window, for the caller to close.
    pub(crate) closes: PropagationWindowTokens,
}

/// Has `node` take in `loads`, which a poll of `run` handed over, while the run is in flight and before what the poll did
/// is delivered: the first poll of each belongs to that poll's windows (spec §3.6, §7.3 item 2).
pub(crate) fn hand_over(node: &NodeRef, run: &Arc<RunControl>, loads: Vec<UnstartedLoad>) -> HandedOver {
    if loads.is_empty() {
        return HandedOver::default();
    }
    let (windows, mut closes): (ServedPropagationWindows, PropagationWindowTokens) = windows_of_a_poll(node, run);
    let (tasks, held): (Vec<LoadTask>, HeldWindows) =
        take_in(node, &Arc::new(LoadOrigin::of_an_emit(node, run)), loads, &windows);
    let mut work: AfterUnlock = AfterUnlock::default();
    first_poll_is_due_no_more(node, &mut work);
    closes.append(drain_returning_tokens(&mut work));
    HandedOver { tasks, windows, held, closes }
}

/// Starts `loads`, handed to outputs by a block of `node` that never runs as the node was disposed of first: they are the
/// outputs' own, and what they give lands in a new window of the current scope (spec §3.6, §10.5).
pub(crate) fn start_without_a_run(node: &NodeRef, loads: Vec<UnstartedLoad>) {
    if loads.is_empty() {
        return;
    }
    let run: Arc<RunControl> = RunControl::for_run(Arc::downgrade(node), node.identity(), None);
    let scope: Arc<Scope> = context::current_scope();
    run.set_scope(&scope);
    let window: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    scope.set_last(&window);
    let windows: ServedPropagationWindows = vec![(window.clone(), WriterSet::new())];
    let writer: Option<WriterId> = Some(node.identity().writer);
    let origin: Arc<LoadOrigin> = Arc::new(LoadOrigin { run: Some(run), scope, windows: windows.clone(), writer });
    let (tasks, held): (Vec<LoadTask>, HeldWindows) = take_in(node, &origin, loads, &windows);
    start_tasks(node, tasks);
    batch::record_held_windows(held);
    let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
    tokens.push(window);
    tokens.close();
}

/// Has `node` take in `loads`, made at `origin`, with no lock held: the tasks of those under way, and what is left of
/// `windows`, which the output of each load holds while it awaits a first poll, whichever that is (spec §3.6).
fn take_in(
    node: &NodeRef,
    origin: &Arc<LoadOrigin>,
    loads: Vec<UnstartedLoad>,
    windows: &ServedPropagationWindows,
) -> (Vec<LoadTask>, HeldWindows) {
    let mut tasks: Vec<LoadTask> = Vec::with_capacity(loads.len());
    let mut left: HeldWindows = HeldWindows::default();
    for UnstartedLoad { value, load, written_in, .. } in loads {
        let task: LoadTask = LoadTask {
            runtime: fast_path::runtime_key(node.identity().runtime()),
            node: Arc::downgrade(node),
            load,
            frame: Frame::new(BatchTarget::Load(origin.clone())),
            written_in: Some(written_in),
            value: Some(value),
            polled_once: false,
            time: TimeForLastEmission::default(),
        };
        left.append(hold(node, task.load.output, windows));
        match node.visible_state_of(task.load.output).takes_in(Box::new(task)) {
            TaskTakenIn::Starts(task) => tasks.push(*task),
            TaskTakenIn::Waits => {}
            TaskTakenIn::Dropped(task) => drop(task),
        }
    }
    (tasks, left)
}

/// Has `output` of `node` hold `windows`; given back where it awaits no first poll.
fn hold(node: &NodeRef, output: Option<u32>, windows: &ServedPropagationWindows) -> HeldWindows {
    node.visible_state_of(output).hold(HeldWindows::wait_in(node, output, windows))
}

/// Starts `tasks`, loads of `node`, on its runtime.
pub(crate) fn start_tasks(node: &NodeRef, tasks: Vec<LoadTask>) {
    for task in tasks {
        spawn(node.identity().runtime(), task, RuntimeOrphan::Drop);
    }
}

/// Polls once, in the call, `load`, brought to `node` by `load` where `origin` says: what it wrote if it has ended, and
/// else its task, which goes on on `runtime` (spec §3.3).
pub(crate) fn first_poll_from_outside(
    node: &NodeRef,
    load: Arc<Load>,
    value: ValueOnceThere,
    origin: Arc<LoadOrigin>,
    runtime: Option<&Handle>,
) -> Result<Option<Written>, Box<LoadTask>> {
    let mut task: Box<LoadTask> = Box::new(LoadTask {
        runtime: fast_path::runtime_key(runtime),
        node: Arc::downgrade(node),
        load,
        frame: Frame::new(BatchTarget::Load(origin)),
        written_in: None,
        value: Some(value),
        polled_once: false,
        time: TimeForLastEmission::default(),
    });
    let polled: LoadPoll = {
        let _context: Option<EnterGuard<'_>> = runtime.map(Handle::enter);
        let _landing: LoadLanding<'_> = LoadLanding::new(node.lifetime());
        // Of no body, it has no emits. Its task polls it again where it is not there yet, and wakes for it from then on.
        task.poll_value(node, &mut Context::from_waker(Waker::noop())).0
    };
    task.polled_once = true;
    batch::record_batch(task.frame.take_batch());
    match polled {
        LoadPoll::Pending => Err(task),
        LoadPoll::Ended(written) => Ok(written),
    }
}

/// Counts a load of a node as landing until dropped, once all it gave is delivered.
struct LoadLanding<'a>(&'a Lifetime);

impl LoadLanding<'_> {
    fn new(lifetime: &Lifetime) -> LoadLanding<'_> {
        lifetime.loads_landing.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        LoadLanding(lifetime)
    }
}

impl Drop for LoadLanding<'_> {
    fn drop(&mut self) {
        self.0.loads_landing.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        crate::testing::progress::bump();
    }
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
        let site: &'static Site = node.site_of(self.load.output);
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

    /// The task waited for a load of `node` that lands in `windows`: it is first polled there, on the writers of both
    /// chains, and in a child of each window it was made in of another scope, whose tokens the caller closes (spec §7.4).
    fn starts_in(&self, node: &NodeRef, windows: &ServedPropagationWindows) -> (HeldWindows, PropagationWindowTokens) {
        let mut windows: ServedPropagationWindows = windows.clone();
        let mut of_other_scopes: ServedPropagationWindows = ServedPropagationWindows::new();
        for (made_in, writers) in &self.origin().windows {
            let mut landed: bool = false;
            for (window, joined) in &mut windows {
                if Arc::ptr_eq(&window.scope, &made_in.scope) {
                    joined.union(writers);
                    landed = true;
                }
            }
            if !landed {
                of_other_scopes.push((made_in.clone(), writers.clone()));
            }
        }
        let (opened, closes): (ServedPropagationWindows, PropagationWindowTokens) = child_windows(&of_other_scopes);
        windows.extend(opened);
        (hold(node, self.load.output, &windows), closes)
    }

    /// Delivers what a poll that began at `since` wrote and recorded, then starts the loads it handed over in turn, and
    /// the one that waited for this one; tokens for the caller to close once it holds no strong reference to the node.
    fn deliver(
        &mut self,
        node: &NodeRef,
        polled: LoadPoll,
        emits: PolledEmits,
        since: Stamp,
    ) -> PropagationWindowTokens {
        let first: bool = !std::mem::replace(&mut self.polled_once, true);
        // Its landing recorded the windows its output held for it, and so did each value its code emitted.
        let mut batch: Batch = self.frame.take_batch();
        let mut held: HeldWindows = batch.held.take_those_of(node, self.load.output);
        let mut written: Option<Written> = match polled {
            LoadPoll::Ended(written) => written,
            LoadPoll::Pending => {
                if first {
                    // Its value was not there at once, so its node is `Pending` for those that look (spec §7.6).
                    held.append(node.visible_state_of(self.load.output).show_pending_for(&self.load));
                }
                None
            }
        };
        let lands: bool = written.as_ref().is_some_and(|written: &Written| written.landed.is_some());
        let run: Option<RunId> = self.origin().run.as_ref().map(|run: &Arc<RunControl>| run.id());
        let is_last: bool = (emits.own_value || (lands && self.load.output.is_none()))
            && ending::note_emission(node.as_node(), &node.scheduling().lock(), run, Some(&self.load));
        let next: Option<Box<LoadTask>> = written.as_mut().and_then(|written: &mut Written| written.next.take());
        let origin: &Arc<LoadOrigin> = self.origin();
        let landed: Stamp = written.as_ref().and_then(|written: &Written| written.landed).unwrap_or_default();
        let mut item: Option<OwnItem<'_>> = None;
        if origin.run.is_some() {
            let stabilized: Stamp =
                if written.is_some() || emits.emitted || first { node.stabilize() } else { Stamp::NONE };
            if stabilized.is_some() {
                node.wake_state_streams();
            }
            // What it gave is an item of its body's, which makes nobody a writer; its emits are too (spec §7.4).
            if written.is_some() || emits.emitted || stabilized.is_some() {
                // The newest of the stabilized: the node's run may have stabilized what this poll changed.
                let stamp: Stamp = landed.max(emits.newest).max(node.stabilized_stamp());
                item = Some(OwnItem { node, stamp, since });
            }
        } else if let Some(written) = &written {
            context::entered(&self.frame, || {
                batch::record_write(node, landed, written.sub_nodes(self.load.output));
            });
            batch.append(self.frame.take_batch());
        }
        let (windows, mut closes): (ServedPropagationWindows, PropagationWindowTokens) = match held.windows() {
            windows if !windows.is_empty() => (windows, PropagationWindowTokens::new()),
            _ if item.is_none() && batch.is_empty() && emits.loads.is_empty() => Default::default(),
            _ => child_windows(&origin.windows),
        };
        let (mut tasks, left): (Vec<LoadTask>, HeldWindows) = take_in(node, origin, emits.loads, &windows);
        batch.held.append(left);
        for task in emits.next.into_iter().chain(next.map(|task: Box<LoadTask>| *task)) {
            let (left, opened): (HeldWindows, PropagationWindowTokens) = task.starts_in(node, &windows);
            batch.held.append(left);
            tasks.push(task);
            closes.append(opened);
        }
        if windows.is_empty() {
            closes.append(deliver_returning_guard_token(batch, &origin.scope));
        } else {
            closes.append(deliver_into(batch, &windows, origin.writer, item));
        }
        closes.append(held.let_go());
        if is_last {
            ending::end_after_last_emission(node);
        }
        start_tasks(node, tasks);
        closes
    }

    fn poll_load(&mut self, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        // Before the check below, so a write that drops the load after it finds a waker.
        self.load.set_waker(cx.waker());
        let _node_held: HoldsNodesForNow = HoldsNodesForNow::of(&self.origin().scope);
        // The one reference of this poll: `settled` may return once it is gone (spec §11.3).
        let Some(node) = RunTaskReference::upgrade(&self.node) else {
            self.value = None;
            return (Poll::Ready(()), PropagationWindowTokens::new());
        };
        let (polled, closes): (Poll<()>, PropagationWindowTokens) = self.poll_for(&node, cx);
        if polled.is_ready() {
            last_item::come_to_rest(&node);
        }
        (polled, closes)
    }

    /// Polls the load for `node` and delivers what it gave, or drops it where `node` awaits it no more.
    fn poll_for(&mut self, node: &NodeRef, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        if !self.write().lands(node.as_node()) {
            self.value = None;
            return (Poll::Ready(()), PropagationWindowTokens::new());
        }
        let _landing: LoadLanding<'_> = LoadLanding::new(node.lifetime());
        let since: Stamp = ids::now();
        let (mut polled, emits): (LoadPoll, PolledEmits) = self.poll_value(node, cx);
        // What it gives just as its time is over still counts.
        let time_is_over: bool = matches!(polled, LoadPoll::Pending) && self.time.is_over(node, cx);
        if time_is_over {
            if !emits.own_value {
                diag::stopped_without_last_emission(node.site_of(self.load.output));
            }
            self.value = None;
            polled = LoadPoll::Ended(self.write().ends_without_value(node.as_node(), None));
        }
        let goes_on: Poll<()> = if matches!(polled, LoadPoll::Pending) { Poll::Pending } else { Poll::Ready(()) };
        let closes: PropagationWindowTokens = self.deliver(node, polled, emits, since);
        if time_is_over {
            ending::end_after_last_emission(node);
        }
        (goes_on, closes)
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
        let node: Option<RunTaskReference> = RunTaskReference::upgrade(&self.node);
        if let Some(node) = node.as_deref().filter(|node: &&NodeRef| self.write().lands(node.as_node())) {
            {
                let _landing: LoadLanding<'_> = LoadLanding::new(node.lifetime());
                let since: Stamp = ids::now();
                let failed: LoadPoll = LoadPoll::Ended(self.fail(node, "runtime shut down".to_string()));
                closes.append(self.deliver(node, failed, PolledEmits::default(), since));
            }
            last_item::come_to_rest(node);
        }
        drop(node);
        crate::engine::lifetime::drops::drop_later(value, None);
        closes.close();
    }
}
