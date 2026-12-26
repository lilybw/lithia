// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body's emits: each `emit { … }` a write of the values it names, the node's own and its outputs', together,
//! committed when it is made (spec §3.6, §3.7 rule 2, §6.1).

use std::cell::RefCell;
use std::future::Future;
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use crate::access::sub_nodes::SubNode;
use crate::api::options::Equals;
use crate::engine::graph::awaited::{LatestWrite, WriteCount};
use crate::engine::graph::ids::{NodeId, RunId, Stamp, next_node_id, next_stamp};
use crate::engine::graph::landing::{
    CommitOrigin, Comparison, Displaced, DisplacedOwn, LandedOutputs, RunComparator, compare, land, land_outputs,
};
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::outputs::{
    AnyOutput, AnyValue, DisplacedOutputs, Emit, Emits, EmitsThatDiffer, OutputCells, compare_together, land_together,
};
use crate::engine::graph::visible_state::phase;
use crate::engine::run::control::RunControl;
use crate::engine::run::future::{PanicPayload, panic_message};
use crate::engine::sync::MutexGuard;
use crate::engine::value_cell::ValueCell;
use crate::{Failure, NodeValue, Site};

/// A run of a body, which each `emit` written in the body names: bound by the body as it starts (spec §3.6).
/// `let run: RunOfBody = run_of_this_body(); emit(run, [emitted(OutputIndex::<u32>::new(0), 3)]);`
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct RunOfBody {
    /// The node, or an id of its own for a source node's creation run, which runs before its node has one.
    node: NodeId,
    run: RunId,
    site: &'static Site,
}

impl RunOfBody {
    /// Whether this is the run `other` names.
    fn is(self, other: RunOfBody) -> bool {
        self.node == other.node && self.run == other.run
    }
}

/// Where the emits of a body being polled or called go; an emit takes a copy before any comparator runs.
#[derive(Clone)]
enum EmitTarget {
    /// A run of a node: each emit commits to it, unless the run was superseded; those of its own value, where the body
    /// emits it, are compared by `own_value` (spec §3.6).
    Run { node: NodeRef, run: Arc<RunControl>, own_value: Option<RunComparator> },
    /// A source host-node's body run at its creation, before the node exists: emits land in its outputs' cells, and
    /// those of its own value in `own`, where the body emits it.
    Creation { outputs: OutputCells, own: Option<Arc<dyn AnyOutput>> },
}

/// The emits of one body: the run they must name, where they go, and how many closures that may not write the thread was
/// inside as the body started, as a source host-node made in such a closure may emit (spec §6.1).
struct DirectedEmits {
    run: RunOfBody,
    target: EmitTarget,
    closures: u32,
    /// Whether the body has emitted since its target was entered, whether or not a value changed.
    emitted: bool,
    /// The values handed over since then, for the run to await (spec §3.6).
    handed: Vec<HandedValue>,
}

/// A value an emit names that can be awaited, once it is there; none where it turns out to be no value.
pub(crate) type ValueOnceThere = Pin<Box<dyn Future<Output = Option<AnyValue>> + Send>>;

/// Whose latest write a handed value is.
enum HandedTo {
    /// An output, at its index.
    Output(u32, Arc<dyn AnyOutput>),
    /// The node's own value, in a run.
    Own(Arc<RunControl>),
    /// The node's own value, in the call that makes the node.
    OwnAtCreation(Arc<dyn AnyOutput>),
}

/// A value handed to an output, or to the node's own, which its run awaits while the body goes on (spec §3.6).
pub(crate) struct HandedValue {
    to: HandedTo,
    write: WriteCount,
    value: ValueOnceThere,
}

impl HandedValue {
    fn latest(&self) -> &LatestWrite {
        match &self.to {
            HandedTo::Output(_, cell) | HandedTo::OwnAtCreation(cell) => cell.latest(),
            HandedTo::Own(run) => &run.own_value,
        }
    }

    /// Whether nothing was written since to what it was handed to.
    pub(crate) fn is_latest(&self) -> bool {
        self.latest().is_latest(self.write)
    }

    /// Whether it is the node's own value.
    pub(crate) fn is_own(&self) -> bool {
        !matches!(self.to, HandedTo::Output(..))
    }

    /// The same value, handed over in the call that made its node, in the node's `run` that goes on awaiting it.
    fn in_run(mut self, run: &Arc<RunControl>) -> HandedValue {
        if let HandedTo::OwnAtCreation(_) = self.to {
            self.latest().arrived(self.write);
            self.write = run.own_value.awaits();
            self.to = HandedTo::Own(run.clone());
        }
        self
    }

    /// Polls it, and writes it to what it was handed to once it is there; whether it is done with.
    fn poll(&mut self, body: RunOfBody, cx: &mut Context<'_>) -> Result<Poll<()>, PanicPayload> {
        if !self.is_latest() {
            return Ok(Poll::Ready(()));
        }
        let polled: Result<Poll<Option<AnyValue>>, PanicPayload> =
            catch_unwind(AssertUnwindSafe(|| self.value.as_mut().poll(cx)));
        match (polled, &self.to) {
            (Ok(Poll::Pending), _) => return Ok(Poll::Pending),
            (Ok(Poll::Ready(None)), _) => {}
            (Ok(Poll::Ready(Some(value))), HandedTo::Output(index, _)) => {
                emit(body, None, vec![Emit { index: *index, value, awaited: Some(self.write) }]);
            }
            (Ok(Poll::Ready(Some(value))), _) => {
                self.latest().arrived(self.write);
                emit(body, Some(value), Vec::new());
            }
            // An output's failure is its own (spec §3.7 rule 5).
            (Err(panic), HandedTo::Output(..)) => {
                self.latest().fail(self.write, Failure::new(panic_message(&*panic), *body.site));
                show_state_of_an_output();
            }
            (Err(panic), _) => {
                self.latest().fail(self.write, Failure::new(panic_message(&*panic), *body.site));
                return Err(panic);
            }
        }
        Ok(Poll::Ready(()))
    }
}

impl Drop for HandedValue {
    fn drop(&mut self) {
        self.latest().arrived(self.write);
    }
}

/// The values a run still awaits, polled together in its task.
#[derive(Default)]
pub(crate) struct HandedValues {
    values: Vec<HandedValue>,
    /// The panic of the node's own value, by its write, which fails the run once it awaits nothing more, unless the value
    /// was written since.
    panicked: Option<(WriteCount, PanicPayload)>,
}

impl HandedValues {
    /// Those handed over in the call that makes a node, still awaited as it ends.
    pub(crate) fn at_creation(values: Vec<HandedValue>) -> HandedValues {
        HandedValues { values: values.into_iter().filter(HandedValue::is_latest).collect(), panicked: None }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty() && self.panicked.is_none()
    }

    /// Whether the node's own value is among them.
    pub(crate) fn await_own(&self) -> bool {
        self.panicked.is_some() || self.values.iter().any(HandedValue::is_own)
    }

    /// Goes on in the run polled here with what the call that made the node left.
    pub(crate) fn go_on_in_run(&mut self) {
        let run: Option<Arc<RunControl>> =
            TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| match &targets.borrow().last()?.target {
                EmitTarget::Run { run, .. } => Some(run.clone()),
                EmitTarget::Creation { .. } => None,
            });
        if let Some(run) = run {
            self.values = self.values.drain(..).map(|value: HandedValue| value.in_run(&run)).collect();
        }
    }

    /// Takes over what the body polled here has handed over since.
    pub(crate) fn take_over(&mut self) -> bool {
        let handed: Vec<HandedValue> = handed_over();
        let any: bool = !handed.is_empty();
        self.values.extend(handed);
        any
    }

    /// Polls them all, each written as it arrives, until none hands over another; panics with the own value's panic
    /// once nothing more is awaited.
    pub(crate) fn poll(&mut self, body: RunOfBody, cx: &mut Context<'_>) -> Poll<()> {
        loop {
            let mut waiting: Vec<HandedValue> = Vec::new();
            for mut value in self.values.drain(..) {
                match value.poll(body, cx) {
                    Ok(Poll::Ready(())) => {}
                    Ok(Poll::Pending) => waiting.push(value),
                    Err(panic) => self.panicked = Some((value.write, panic)),
                }
            }
            self.values = waiting;
            if !self.take_over() {
                break;
            }
        }
        if !self.values.is_empty() {
            return Poll::Pending;
        }
        match self.panicked.take() {
            Some((write, panic)) if own_value_is_still(write) => resume_unwind(panic),
            _ => Poll::Ready(()),
        }
    }
}

/// Whether `write` is still the latest of its node's own value by the run polled here.
fn own_value_is_still(write: WriteCount) -> bool {
    TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        targets.borrow().last().is_some_and(|body: &DirectedEmits| match &body.target {
            EmitTarget::Run { run, .. } => run.own_value.is_latest(write),
            EmitTarget::Creation { .. } => false,
        })
    })
}

/// The values the body polled or called here has handed over since they were last taken.
pub(crate) fn handed_over() -> Vec<HandedValue> {
    TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        targets
            .borrow_mut()
            .last_mut()
            .map(|body: &mut DirectedEmits| std::mem::take(&mut body.handed))
            .unwrap_or_default()
    })
}

/// Moves the state stamp of the node whose run is polled here, whose readers read an output's state too, and wakes its
/// streams: an output began to await a value, or failed (spec §7.6).
fn show_state_of_an_output() {
    let run: Option<(NodeRef, Arc<RunControl>)> =
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| match &targets.borrow().last()?.target {
            EmitTarget::Run { node, run, .. } => Some((node.clone(), run.clone())),
            EmitTarget::Creation { .. } => None,
        });
    if let Some((node, run)) = run {
        let stamp: Stamp = next_stamp();
        node.visible_state().stamps.set_state_or_error(SubNode::STATE, stamp);
        node.visible_state().stamps.set_state_or_error(SubNode::ERROR, stamp);
        run.note_stamp(stamp);
        node.visible_state().stamps.wake();
    }
}

/// Hands `value` to the output at `index`, or to the node's own value, of the run `written_in`, which awaits it while
/// the body goes on; what it still awaited there is dropped (spec §3.6).
#[track_caller]
pub(crate) fn hand(written_in: RunOfBody, index: Option<u32>, value: ValueOnceThere) {
    let target: EmitTarget = directed(written_in, false);
    let output = |outputs: &[Arc<dyn AnyOutput>], index: u32| -> HandedTo {
        HandedTo::Output(index, outputs[index as usize].clone())
    };
    let to: HandedTo = match (&target, index) {
        (EmitTarget::Run { node, .. }, Some(index)) => output(node.outputs(), index),
        (EmitTarget::Creation { outputs, .. }, Some(index)) => output(outputs, index),
        (EmitTarget::Run { run, .. }, None) => HandedTo::Own(run.clone()),
        (EmitTarget::Creation { own: Some(own), .. }, None) => HandedTo::OwnAtCreation(own.clone()),
        (EmitTarget::Creation { own: None, .. }, None) => {
            unreachable!("lithia: a body emits its node's value, undeclared")
        }
    };
    let (latest, shows): (&LatestWrite, bool) = match &to {
        HandedTo::Output(_, cell) => {
            let shows: bool = !cell.shows_with_next();
            cell.lands_next_if_first();
            (cell.latest(), shows)
        }
        HandedTo::OwnAtCreation(cell) => (cell.latest(), false),
        HandedTo::Own(run) => (&run.own_value, false),
    };
    let write: WriteCount = latest.awaits();
    if shows {
        show_state_of_an_output();
    }
    TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        if let Some(body) = targets.borrow_mut().last_mut() {
            body.handed.push(HandedValue { to, write, value });
        }
    });
}

/// Where the emits of the run `written_in` go; panics unless it is polled here, outside every closure that may not write.
#[track_caller]
fn directed(written_in: RunOfBody, emits: bool) -> EmitTarget {
    let directed: Result<(EmitTarget, u32), Option<RunOfBody>> =
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| match targets.borrow_mut().last_mut() {
            Some(body) if body.run.is(written_in) => {
                body.emitted |= emits;
                Ok((body.target.clone(), body.closures))
            }
            polled => Err(polled.map(|body: &mut DirectedEmits| body.run)),
        });
    let (target, outside): (EmitTarget, u32) = match directed {
        Ok(directed) => directed,
        Err(polled) => refuse_carried(written_in, polled),
    };
    // An emit takes its node's write lock, as a write does, so a closure its body entered may not emit; one the
    // node was made in may, as its creation run takes no lock (spec §6.1).
    crate::engine::context::assert_no_closure_since(outside, "`emit`");
    target
}

crate::engine::sync::thread_local! {
    /// Where the bodies being polled on this thread that may emit do, innermost last.
    static TARGETS: RefCell<Vec<DirectedEmits>> = const { RefCell::new(Vec::new()) };
}

/// Directs a body's emits while it is polled or called; a body run inside another's, as a source host-node's creation
/// run is, has its own.
#[must_use = "emits are directed only while the sink lives"]
pub(crate) struct EmitCollector(PhantomData<*const ()>);

impl EmitCollector {
    /// Directs the emits of a run of `node` to it; those of its own value, where its body emits it, are compared by
    /// `own_value`.
    pub(crate) fn run(node: NodeRef, run: Arc<RunControl>, own_value: Option<RunComparator>) -> EmitCollector {
        let named: RunOfBody = RunOfBody { node: node.identity().id, run: run.id(), site: node.identity().site };
        EmitCollector::enter(named, EmitTarget::Run { node, run, own_value })
    }

    /// Directs the emits of the creation run of a source node made at `site` to its outputs' cells, `outputs`, and those
    /// of its own value, where its body emits it, to `own`.
    pub(crate) fn creation(
        site: &'static Site,
        outputs: OutputCells,
        own: Option<Arc<dyn AnyOutput>>,
    ) -> EmitCollector {
        let named: RunOfBody = RunOfBody { node: next_node_id(), run: RunId::NONE, site };
        EmitCollector::enter(named, EmitTarget::Creation { outputs, own })
    }

    fn enter(run: RunOfBody, target: EmitTarget) -> EmitCollector {
        let entered: DirectedEmits = DirectedEmits {
            run,
            target,
            closures: crate::engine::context::closure_depth(),
            emitted: false,
            handed: Vec::new(),
        };
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().push(entered));
        EmitCollector(PhantomData)
    }

    /// Whether the body has emitted since the sink was entered, whether or not a value changed (spec §7.3 item 4).
    pub(crate) fn emitted(&self) -> bool {
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
            targets.borrow().last().is_some_and(|body: &DirectedEmits| body.emitted)
        })
    }
}

impl Drop for EmitCollector {
    fn drop(&mut self) {
        let left: Option<DirectedEmits> =
            TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().pop());
        drop(left);
    }
}

/// The run of the body being polled or called, for the emits written in it.
#[doc(hidden)]
pub fn run_of_this_body() -> RunOfBody {
    TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| match targets.borrow().last() {
        Some(body) => body.run,
        None => unreachable!("lithia: a body that emits is polled with its emits directed"),
    })
}

/// Names the run of the body polled here `started_as`, for this poll: a source node's block runs in the call
/// that makes its node, and an async block it handed over, awaited in the node's run, emits for the run it started in (spec §3.6).
pub(crate) fn polled_as(started_as: RunOfBody) {
    TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        if let Some(body) = targets.borrow_mut().last_mut() {
            body.run = started_as;
        }
    });
}

/// Panics for an emit written in the body whose run is `written_in` that ran while `polled`, if any, was the innermost
/// body polled here with its emits directed: it is that run's write, and no other's (spec §3.6).
#[cold]
#[inline(never)]
#[track_caller]
fn refuse_carried(written_in: RunOfBody, polled: Option<RunOfBody>) -> ! {
    // A body that emits nothing directs no emits, and is known by its run's frame.
    let elsewhere = || -> Option<&'static Site> {
        crate::engine::context::creating_run()
            .and_then(|run: Arc<RunControl>| Some(run.node.upgrade()?.identity().site))
    };
    let ran: String = match (polled, polled.map(|polled: RunOfBody| polled.site).or_else(elsewhere)) {
        (Some(polled), _) if polled.node == written_in.node => "in a later run of it".to_string(),
        (_, Some(site)) => format!("inside the body at {site}"),
        (_, None) => "outside any body".to_string(),
    };
    panic!(
        "lithia: an `emit` written in the body at {} ran {ran}; it is a write by the run of the body it is written in",
        written_in.site
    )
}

/// Commits the values one `emit { … }` names, `own` the node's own, to the node of the run `written_in`, which is polled
/// here: a write, visible at once, refused once that run is superseded (spec §3.6, §3.7 rule 2, §6.1).
#[track_caller]
pub(crate) fn emit(written_in: RunOfBody, own: Option<AnyValue>, mut emits: Emits) {
    let target: EmitTarget = directed(written_in, true);
    match target {
        EmitTarget::Run { node, run, own_value } => {
            debug_assert!(own.is_none() || own_value.is_some(), "lithia: a body emits its node's value, undeclared");
            if own.is_some() {
                run.own_value.written();
            }
            for emit in emits.iter().filter(|emit: &&Emit| emit.awaited.is_none()) {
                node.outputs()[emit.index as usize].latest().written();
            }
            commit(&node, &run, own.zip(own_value), emits);
        }
        EmitTarget::Creation { outputs, own: own_cell } => {
            debug_assert!(own.is_none() || own_cell.is_some(), "lithia: a body emits its node's value, undeclared");
            let own: Option<(AnyValue, Arc<dyn AnyOutput>)> = own.zip(own_cell);
            if let Some((_, cell)) = &own {
                cell.latest().written();
            }
            emits.iter().for_each(|emit: &Emit| outputs[emit.index as usize].latest().written());
            // Compared before any output lands, as they are with one another (spec §3.7 rule 2).
            let differs: bool =
                own.as_ref().is_some_and(|(value, cell): &(AnyValue, Arc<dyn AnyOutput>)| cell.differs_any(value));
            let outputs_differ: EmitsThatDiffer = compare_together(&outputs, &emits);
            let mut displaced: DisplacedOutputs = Vec::new();
            land_together(
                &outputs,
                &mut emits,
                outputs_differ,
                &mut displaced,
                |cell: &dyn AnyOutput, emit: Emit, displaced: &mut DisplacedOutputs| {
                    // Before the node exists, so no reader can see it yet and no stamp is due.
                    cell.land_any(emit.value, displaced, &|| Stamp::NONE);
                },
            );
            crate::engine::graph::outputs::release(&outputs, displaced, None);
            if let Some((value, cell)) = own {
                let mut displaced: DisplacedOutputs = Vec::new();
                if differs {
                    cell.land_any(value, &mut displaced, &|| Stamp::NONE);
                } else {
                    displaced.push((0, value));
                }
                // The cell's index is 0, as a node's own value is no output's.
                crate::engine::graph::outputs::release(std::slice::from_ref(&cell), displaced, None);
            }
        }
    }
}

/// Whether `run` is still its node's current run, whose items land: asked under the node's write lock, which a write
/// and a disposal hold, and under its code's lock, which a keyed refresh holds (spec §7.3 item 4, §8, §10.5).
#[inline]
fn is_current(node: &dyn AnyNode, run: &RunControl) -> bool {
    !run.is_cancelled()
        && node.scheduling().current_run.load(std::sync::atomic::Ordering::SeqCst) == run.id()
        && !node.visible_state().is_ghost()
}

/// Makes one write of `items` of `run` to `node`: `compare` runs their comparators and `land` lands them, both under
/// the node's write lock and `land` under its code's lock too. Neither runs once the run is no longer its node's
/// current one, so a superseded run's items are discarded, and so are a block's that a keyed refresh replaced while
/// they were compared; `None` then, with the items left to the caller (spec §7.3 item 4, §8).
fn write_items<Items, Compared, Landed>(
    node: &dyn AnyNode,
    run: &RunControl,
    items: &mut Items,
    compare: impl FnOnce(&Items) -> Compared,
    land: impl FnOnce(&mut Items, Compared) -> Landed,
) -> Option<Landed> {
    let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();
    if !is_current(node, run) {
        return None;
    }
    // Comparators are the user's code: they run with the write lock alone held.
    let mut compared_and_land = Some((compare(items), land));
    let mut landed: Option<Landed> = None;
    node.while_code_is_held(&mut || {
        if is_current(node, run)
            && let Some((compared, land)) = compared_and_land.take()
        {
            landed = Some(land(items, compared));
        }
    });
    landed
}

/// Commits `own`, with the comparator it is compared by, and `emits` of `run` to `node` as one write, unless the run
/// was superseded (spec §3.6, §3.7 rule 2).
fn commit(node: &NodeRef, run: &RunControl, own: Option<(AnyValue, RunComparator)>, emits: Emits) {
    let (own, equals): (Option<AnyValue>, Option<RunComparator>) = own.unzip();
    let mut items: (Option<AnyValue>, Emits) = (own, emits);
    let mut left: DisplacedOutputs = Vec::new();
    let mut landed_own: Option<(bool, DisplacedOwn)> = None;
    let mut arrived_equal: bool = false;
    let landed: Option<LandedOutputs> = write_items(
        &**node,
        run,
        &mut items,
        // Compared before any lands, the own value and the outputs with one another, so a comparator that panics
        // leaves every value as it was (spec §3.7 rule 2).
        |(own, emits): &(Option<AnyValue>, Emits)| -> (Option<Comparison>, EmitsThatDiffer) {
            let own: Option<Comparison> = own
                .as_ref()
                .zip(equals.as_ref())
                .map(|(value, equals): (&AnyValue, &RunComparator)| node.compare_own(value, equals));
            (own, compare_together(node.outputs(), emits))
        },
        |(own, emits): &mut (Option<AnyValue>, Emits), (comparison, differs): (Option<Comparison>, EmitsThatDiffer)| {
            let awaited: Option<(u32, WriteCount)> =
                emits.iter().find_map(|emit: &Emit| Some((emit.index, emit.awaited?)));
            let awaited: Option<(&LatestWrite, WriteCount)> =
                awaited.map(|(index, write): (u32, WriteCount)| (node.outputs()[index as usize].latest(), write));
            if awaited.is_some_and(|(latest, write): (&LatestWrite, WriteCount)| !latest.is_latest(write)) {
                // Written since, from outside: its latest write stands.
                left.extend(emits.drain(..).map(|emit: Emit| (emit.index, emit.value)));
                return LandedOutputs::nothing();
            }
            let landed: LandedOutputs = land_outputs(node.as_node(), emits, differs, &mut left);
            if let Some((latest, write)) = awaited {
                latest.arrived(write);
                arrived_equal = !landed.newest.is_some();
            }
            if landed.newest.is_some() {
                run.note_stamp(landed.newest);
            }
            landed_own = own
                .take()
                .zip(comparison)
                .map(|(value, comparison): (AnyValue, Comparison)| node.land_own(value, comparison, run));
            // An emit is an item, changed or not: a success, which ends `Pending` (spec §3.4).
            if landed_own.is_none() && run.own_value.is_awaiting() {
                // Its outputs are there, and its own value alone is not.
                node.visible_state().transition(phase::OWN_VALUE_ONLY, 0);
            } else {
                node.visible_state().succeed(phase::PENDING);
            }
            landed
        },
    );
    if arrived_equal {
        show_state_of_an_output();
    }
    let Some(landed) = landed else {
        // Refused, so nothing took them.
        crate::engine::lifetime::drops::drop_later(items, node.identity().runtime());
        return;
    };
    // Its streams are woken with no lock of the node held, as its outputs' are below (spec §11.4 step 1).
    if let Some((changed, release)) = landed_own {
        if changed {
            node.visible_state().notify_changes();
        }
        release(node.identity().runtime());
    }
    crate::engine::graph::outputs::release(node.outputs(), left, node.identity().runtime());
    landed.announce(node.as_node());
}

/// Writes the value a body returned, its run's last item: `emit { node: value }` as the body's last act, compared by
/// `equals`, without the box an emit written in the body makes (spec §3.6, §6.4).
pub(crate) fn returned<K: NodeValue>(
    node: &NodeRef,
    cell: &ValueCell<K>,
    run: &RunControl,
    value: K,
    equals: Option<&Equals<K>>,
) {
    let mut displaced: Displaced<K> = Displaced::default();
    let mut item: Option<K> = Some(value);
    let changed: Option<bool> = write_items(
        &**node,
        run,
        &mut item,
        |item: &Option<K>| -> Option<Comparison> {
            item.as_ref().map(|value: &K| compare(node.as_node(), cell, None, value, equals))
        },
        |item: &mut Option<K>, comparison: Option<Comparison>| -> bool {
            item.take().zip(comparison).is_some_and(|(value, comparison): (K, Comparison)| {
                land(node.as_node(), cell, value, comparison, CommitOrigin::Item(run), &mut displaced).is_some()
            })
        },
    );
    match changed {
        // Refused: dropped, as what a commit displaces is, once the write lock is released.
        None => displaced.discarded = item,
        // Its streams are woken with no lock of the node held (spec §11.4 step 1).
        Some(true) => node.visible_state().notify_changes(),
        Some(false) => {}
    }
    displaced.release(node.identity().runtime());
}

#[cfg(all(test, target_pointer_width = "64", not(lithia_loom)))]
mod tests {
    use super::HandedValue;
    use crate::engine::graph::awaited::LatestWrite;

    #[test]
    fn an_awaited_value_takes_six_words_beside_its_future_and_what_it_is_for_five() {
        assert_eq!((size_of::<HandedValue>(), size_of::<LatestWrite>()), (48, 40));
    }
}
