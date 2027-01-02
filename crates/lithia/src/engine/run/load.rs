// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A load's task: polls a value a node awaits, one task a load, and lands it, fails the node with it, or ends once a
//! later write, a rerun, or the end of the node or its runtime drops it (spec §3.6, §3.7, §8).

use std::collections::VecDeque;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use smallvec::SmallVec;
use tokio::runtime::{EnterGuard, Handle};

use crate::engine::context::{self, BatchTarget, Frame};
use crate::engine::diag;
use crate::engine::exec::fast_path::{self, RuntimeKey};
use crate::engine::exec::spawn::{RuntimeOrphan, spawn};
use crate::engine::graph::ids::{self, RunId, Stamp, WriterId};
use crate::engine::graph::keyed::LastGiven;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::load::{Load, ValueOnceThere};
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::outputs::AnyValue;
use crate::engine::graph::propagation_window::PropagationWindowTokens;
use crate::engine::graph::scope::{HoldsNodesForNow, Scope};
use crate::engine::lifetime::{ending, last_item};
use crate::engine::protocol::batch::{self, Batch};
use crate::engine::protocol::deliver::{OwnItem, ServedPropagationWindows, deliver_beside_the_runs, served_by};
use crate::engine::run::control::RunControl;
use crate::engine::run::emit::{
    EmitCollector, OwnValueGivenBy, PolledEmits, RunOfBody, Write, Written, WrittenBy, write_value,
};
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
    pub(crate) fn of_an_emit(node: &NodeRef, run: &Arc<RunControl>) -> LoadOrigin {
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
    /// Where the load was made.
    origin: Arc<LoadOrigin>,
    /// The run of the body that emitted it; none for one brought from outside.
    written_in: Option<RunOfBody>,
    /// None once the task has ended.
    value: Option<ValueOnceThere>,
    time: TimeForLastEmission,
}

/// What the loads a poll handed over came to.
#[derive(Default)]
pub(crate) struct FirstSteps {
    /// The tasks of those whose value was not there at once, to start once what the poll did is delivered.
    pub(crate) go_on: SmallVec<[Box<LoadTask>; 1]>,
    /// The windows they were made in, each with the writers of its chain, those of a load that had waited for one of
    /// them included (spec §7.4).
    pub(crate) made_in: ServedPropagationWindows,
}

impl FirstSteps {
    /// Joins `waited_in`, where a load was made that waited for one of these: the writers of both chains in a window of
    /// the same scope, and each window of another scope (spec §7.4).
    fn join(&mut self, waited_in: &ServedPropagationWindows) {
        for (window, writers) in waited_in {
            let mut of_the_scope: bool = false;
            for (made_in, joined) in &mut self.made_in {
                if Arc::ptr_eq(&made_in.scope, &window.scope) {
                    joined.union(writers);
                    of_the_scope = true;
                }
            }
            if !of_the_scope {
                self.made_in.push((window.clone(), writers.clone()));
            }
        }
    }
}

/// Takes the first step of each load that a poll handed `node` at `origin`, and of each that their code hands over in turn,
/// with no lock held and before what the poll did is delivered: what they give joins `polled` and `batch`, the poll's own
/// (spec §3.6, §7.3 item 2).
pub(crate) fn take_first_steps(
    node: &NodeRef,
    origin: &Arc<LoadOrigin>,
    polled: &mut PolledEmits,
    batch: &mut Batch,
) -> FirstSteps {
    let mut steps: FirstSteps = FirstSteps { go_on: SmallVec::new(), made_in: origin.windows.clone() };
    let mut origin: Arc<LoadOrigin> = origin.clone();
    let mut due: VecDeque<Box<LoadTask>> = VecDeque::new();
    loop {
        due.extend(polled.loads.drain(..).map(|load: UnstartedLoad| LoadTask::of_an_emit(node, &origin, load)));
        for waited in polled.next.drain(..) {
            steps.join(&waited.origin.windows);
            due.push_back(waited);
        }
        let Some(task) = due.pop_front() else { return steps };
        // Its node keeps one that waits for another, and one that a later write dropped ends here.
        let Ok(mut task) = node.visible_state_of(task.load.output).takes_in(task) else { continue };
        let (step, emits): (Poll<Option<Written>>, PolledEmits) = task.first_step(node);
        batch.append(task.frame.take_batch());
        polled.append(emits);
        origin = task.origin.clone();
        match step {
            Poll::Pending => steps.go_on.push(task),
            Poll::Ready(written) => task.gave(written, polled),
        }
    }
}

/// Takes the first steps of `loads`, handed to outputs by a block of `node` that never runs as the node was disposed of
/// first: they are the outputs' own, and what they give lands in a new window of the current scope (spec §3.6, §10.5).
pub(crate) fn start_without_a_run(node: &NodeRef, loads: Vec<UnstartedLoad>) {
    if loads.is_empty() {
        return;
    }
    let run: Arc<RunControl> = RunControl::for_run(Arc::downgrade(node), node.identity(), None);
    let scope: Arc<Scope> = context::current_scope();
    run.set_scope(&scope);
    let writer: Option<WriterId> = Some(node.identity().writer);
    let windows: ServedPropagationWindows = ServedPropagationWindows::new();
    let origin: Arc<LoadOrigin> = Arc::new(LoadOrigin { run: Some(run), scope, windows, writer });
    let polled: PolledEmits = PolledEmits { loads, ..PolledEmits::default() };
    let _context: Option<EnterGuard<'_>> = node.identity().runtime().map(Handle::enter);
    let _landing: LoadLanding<'_> = LoadLanding::new(node.lifetime());
    deliver(node, &origin, polled, Batch::default(), ids::now()).close();
}

/// Ends a poll that began at `since` and did `polled` and `batch`, for loads of `node` made at `origin`, one of which its
/// caller counts as landing: takes the first steps of what it handed over, delivers what they all did, and starts the tasks
/// of those that go on; tokens for the caller to close once it holds no strong reference to the node.
fn deliver(
    node: &NodeRef,
    origin: &Arc<LoadOrigin>,
    mut polled: PolledEmits,
    mut batch: Batch,
    since: Stamp,
) -> PropagationWindowTokens {
    let FirstSteps { go_on, made_in }: FirstSteps = take_first_steps(node, origin, &mut polled, &mut batch);
    let run: Option<RunId> = origin.run.as_ref().map(|run: &Arc<RunControl>| run.id());
    let is_last: bool = polled.own_value.as_ref().is_some_and(|given_by: &OwnValueGivenBy| {
        ending::note_emission(node.as_node(), &node.scheduling().lock(), run, Some(given_by), 1)
    });
    let item: Option<OwnItem<'_>> = polled.emitted.then(|| {
        if node.stabilize().is_some() {
            node.wake_state_streams();
        }
        // The newest of the stabilized: the node's run may have stabilized what this poll changed.
        OwnItem { node, stamp: polled.newest.max(node.stabilized_stamp()), since }
    });
    let closes: PropagationWindowTokens = deliver_beside_the_runs(batch, &made_in, origin.writer, item, &origin.scope);
    if is_last {
        ending::end_after_last_emission(node);
    }
    start_tasks(node, go_on);
    closes
}

/// Starts `tasks`, loads of `node`, on its runtime.
pub(crate) fn start_tasks(node: &NodeRef, tasks: SmallVec<[Box<LoadTask>; 1]>) {
    for task in tasks {
        spawn(node.identity().runtime(), task, RuntimeOrphan::Drop);
    }
}

/// Takes the first step, in the call, of `load`, brought to `node` by `load` where `origin` says: what it wrote if it has
/// ended, and else its task, which goes on on `runtime` (spec §3.3).
pub(crate) fn first_step_from_outside(
    node: &NodeRef,
    load: Arc<Load>,
    value: ValueOnceThere,
    origin: Arc<LoadOrigin>,
    runtime: Option<&Handle>,
) -> Result<Option<Written>, Box<LoadTask>> {
    let mut task: Box<LoadTask> = LoadTask::new(node, runtime, (load, value), origin, None);
    let _context: Option<EnterGuard<'_>> = runtime.map(Handle::enter);
    let _landing: LoadLanding<'_> = LoadLanding::new(node.lifetime());
    // Of no body, it emits nothing beside what it wrote.
    let (step, _): (Poll<Option<Written>>, PolledEmits) = task.first_step(node);
    batch::record_batch(task.frame.take_batch());
    match step {
        Poll::Pending => Err(task),
        Poll::Ready(written) => Ok(written),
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

impl LoadTask {
    /// That of `load`, whose value is `value`, made for `node` at `origin`, to run on `runtime`.
    fn new(
        node: &NodeRef,
        runtime: Option<&Handle>,
        (load, value): (Arc<Load>, ValueOnceThere),
        origin: Arc<LoadOrigin>,
        written_in: Option<RunOfBody>,
    ) -> Box<LoadTask> {
        Box::new(LoadTask {
            runtime: fast_path::runtime_key(runtime),
            node: Arc::downgrade(node),
            load,
            frame: Frame::new(BatchTarget::Load(origin.clone())),
            origin,
            written_in,
            value: Some(value),
            time: TimeForLastEmission::default(),
        })
    }

    /// That of a load which a poll at `origin` handed `node`.
    fn of_an_emit(node: &NodeRef, origin: &Arc<LoadOrigin>, handed_over: UnstartedLoad) -> Box<LoadTask> {
        let UnstartedLoad { value, load, written_in }: UnstartedLoad = handed_over;
        LoadTask::new(node, node.identity().runtime(), (load, value), origin.clone(), Some(written_in))
    }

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
        match catch_unwind(AssertUnwindSafe(|| write_value(node, &self.write(), value))) {
            Ok(written) => written,
            Err(panic) => self.fail(node, panic_message(&*panic)),
        }
    }

    /// Polls the load once under its frame, and writes what it gave.
    fn poll_value(&mut self, node: &NodeRef, cx: &mut Context<'_>) -> (Poll<Option<Written>>, PolledEmits) {
        let Some(mut value) = self.value.take() else { return (Poll::Ready(None), PolledEmits::default()) };
        let polled: (Poll<Option<Written>>, PolledEmits) = context::entered(&self.frame, || {
            // An emit in the value's own code to what the load is for is an item of the load, and any other a write of the
            // body's run, which goes on in this task (spec §3.6).
            let run: Option<&Arc<RunControl>> = self.origin.run.as_ref();
            let sink: Option<EmitCollector> =
                run.zip(self.written_in).map(|(run, written_in): (&Arc<RunControl>, RunOfBody)| {
                    EmitCollector::load(node.clone(), run.clone(), written_in, self.load.clone())
                });
            let polled: Result<Poll<Option<AnyValue>>, PanicPayload> = {
                let _paused: fast_path::FastPathPaused = fast_path::pause();
                catch_unwind(AssertUnwindSafe(|| value.as_mut().poll(cx)))
            };
            let mut emits: PolledEmits = sink.map(EmitCollector::finish).unwrap_or_default();
            let written: Poll<Option<Written>> = match polled {
                Ok(polled) => polled.map(|value: Option<AnyValue>| self.land(node, value)),
                Err(panic) => Poll::Ready(self.fail(node, panic_message(&*panic))),
            };
            let landed: bool = matches!(&written, Poll::Ready(Some(written)) if written.landed.is_some());
            if landed && self.load.output.is_none() {
                emits.own_value = Some(OwnValueGivenBy::Load(self.load.clone()));
            }
            (written, emits)
        });
        if polled.0.is_pending() {
            self.value = Some(value);
        }
        polled
    }

    /// Takes the first step of the load: where its value is not there at once, its node is `Pending` for those that look
    /// (spec §7.6), and its task, which polls it again as it starts, wakes for it from then on.
    fn first_step(&mut self, node: &NodeRef) -> (Poll<Option<Written>>, PolledEmits) {
        let polled: (Poll<Option<Written>>, PolledEmits) =
            self.poll_value(node, &mut Context::from_waker(Waker::noop()));
        if polled.0.is_pending() {
            node.visible_state_of(self.load.output).show_pending_for(&self.load);
        }
        polled
    }

    /// Adds what the load `written` for its body gave to `polled`, the poll it landed in.
    fn gave(&self, written: Option<Written>, polled: &mut PolledEmits) {
        if let Some(written) = written {
            polled.emitted = true;
            polled.take_in(written);
        }
    }

    /// Delivers what a poll that began at `since` wrote, as `deliver` does.
    fn deliver(
        &self,
        node: &NodeRef,
        written: Option<Written>,
        mut polled: PolledEmits,
        since: Stamp,
    ) -> PropagationWindowTokens {
        if self.origin.run.is_some() {
            // What it gave is an item of its body's, which makes nobody a writer; its emits are too (spec §7.4).
            self.gave(written, &mut polled);
        } else if let Some(written) = written {
            context::entered(&self.frame, || {
                batch::record_write(node, written.landed.unwrap_or_default(), written.sub_nodes(self.load.output));
            });
        }
        deliver(node, &self.origin, polled, self.frame.take_batch(), since)
    }

    fn poll_load(&mut self, cx: &mut Context<'_>) -> (Poll<()>, PropagationWindowTokens) {
        // Before the check below, so a write that drops the load after it finds a waker.
        self.load.set_waker(cx.waker());
        let _node_held: HoldsNodesForNow = HoldsNodesForNow::of(&self.origin.scope);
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
        let (mut polled, emits): (Poll<Option<Written>>, PolledEmits) = self.poll_value(node, cx);
        // What it gives just as its time is over still counts.
        let time_is_over: bool = polled.is_pending() && self.time.is_over(node, cx);
        if time_is_over {
            if emits.own_value.is_none() {
                diag::stopped_without_last_emission(node.site_of(self.load.output));
            }
            self.value = None;
            polled = Poll::Ready(self.write().ends_without_value(node.as_node(), None));
        }
        let (goes_on, written): (Poll<()>, Option<Written>) = match polled {
            Poll::Pending => (Poll::Pending, None),
            Poll::Ready(written) => (Poll::Ready(()), written),
        };
        let closes: PropagationWindowTokens = self.deliver(node, written, emits, since);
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
                let failed: Option<Written> = self.fail(node, "runtime shut down".to_string());
                closes.append(self.deliver(node, failed, PolledEmits::default(), since));
            }
            last_item::come_to_rest(node);
        }
        drop(node);
        crate::engine::lifetime::drops::drop_later(value, None);
        closes.close();
    }
}
