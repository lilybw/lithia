// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body's emits: each `emit { … }` a write of the values it names, the node's own and its outputs', together,
//! committed when it is made (spec §3.6, §3.7 rule 2, §6.1).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::engine::graph::header::{Header, phase};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{Comparison, DisplacedOwn, LandedOutputs, NodeRef, RunComparator, land_outputs};
use crate::engine::graph::outputs::{AnyOutput, AnyValue, DisplacedOutputs, Emit, Emits, OutputCells, land_together};
use crate::engine::run::control::RunControl;
use crate::engine::sync::MutexGuard;

/// Where the emits of a body being polled or called go.
enum EmitTarget {
    /// A run of a node: each emit commits to it, unless the run was superseded; `emitted` once one was made since the
    /// target was entered, whether or not it changed a value. `equals`, for a body that emits its node's own value.
    Run { node: NodeRef, run: Arc<RunControl>, equals: Option<RunComparator>, emitted: bool },
    /// A source host-node's body run at its creation, before the node exists: emits land in its outputs' cells, and
    /// those of its own value in `own`, where the body emits it.
    Creation { outputs: OutputCells, own: Option<Arc<dyn AnyOutput>> },
}

/// The panic of an emit of a node's own value inside the body of another node, which does not emit its own: a closure
/// of the one called in the other.
const ANOTHER_BODYS_NODE: &str = "lithia: `emit` of another body's node";

/// The emits of one body: where they go, and how many closures that may not write the thread was inside as the body
/// started, as a source host-node made in such a closure may emit (spec §6.1).
struct DirectedEmits {
    target: EmitTarget,
    closures: u32,
}

/// What an emit commits to, taken out of the thread's targets before any comparator runs.
enum EmitDestination {
    Run(NodeRef, Arc<RunControl>, Option<RunComparator>),
    Creation(OutputCells, Option<Arc<dyn AnyOutput>>),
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
    /// `equals`.
    pub(crate) fn run(node: NodeRef, run: Arc<RunControl>, equals: Option<RunComparator>) -> EmitCollector {
        EmitCollector::enter(EmitTarget::Run { node, run, equals, emitted: false })
    }

    /// Directs the emits of a source host-node's creation run to its outputs' cells, `outputs`, and those of its own
    /// value, where its body emits it, to `own`.
    pub(crate) fn creation(outputs: OutputCells, own: Option<Arc<dyn AnyOutput>>) -> EmitCollector {
        EmitCollector::enter(EmitTarget::Creation { outputs, own })
    }

    fn enter(target: EmitTarget) -> EmitCollector {
        let entered: DirectedEmits = DirectedEmits { target, closures: crate::engine::context::closure_depth() };
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().push(entered));
        EmitCollector(PhantomData)
    }

    /// Whether the body has emitted since the sink was entered, whether or not a value changed (spec §7.3 item 4).
    pub(crate) fn emitted(&self) -> bool {
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
            matches!(targets.borrow().last(), Some(DirectedEmits { target: EmitTarget::Run { emitted: true, .. }, .. }))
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

/// Commits the values one `emit { … }` names, `own` the node's own, to the running node: a write, visible at once,
/// refused once its run is superseded (spec §3.6, §3.7 rule 2, §6.1).
#[track_caller]
pub(crate) fn emit(own: Option<AnyValue>, mut emits: Emits) {
    // An emit takes its node's write lock, as a write does, so a closure its body entered may not emit; one the
    // node was made in may, as its creation run takes no lock (spec §6.1).
    let outside: u32 = TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        targets.borrow().last().map_or(0, |body: &DirectedEmits| body.closures)
    });
    crate::engine::context::assert_no_closure_since(outside, "`emit`");
    let destination: Option<EmitDestination> =
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| match &mut targets.borrow_mut().last_mut()?.target {
            EmitTarget::Run { node, run, equals, emitted } => {
                *emitted = true;
                Some(EmitDestination::Run(node.clone(), run.clone(), equals.clone()))
            }
            EmitTarget::Creation { outputs, own } => Some(EmitDestination::Creation(outputs.clone(), own.clone())),
        });
    match destination {
        Some(EmitDestination::Run(node, run, equals)) => {
            assert!(own.is_none() || equals.is_some(), "{ANOTHER_BODYS_NODE}");
            commit(&node, &run, own.zip(equals), emits);
        }
        Some(EmitDestination::Creation(outputs, own_cell)) => {
            assert!(own.is_none() || own_cell.is_some(), "{ANOTHER_BODYS_NODE}");
            let own: Option<(AnyValue, Arc<dyn AnyOutput>)> = own.zip(own_cell);
            // Compared before any output lands, as they are with one another (spec §3.7 rule 2).
            let differs: bool =
                own.as_ref().is_some_and(|(value, cell): &(AnyValue, Arc<dyn AnyOutput>)| cell.differs_any(value));
            let mut displaced: DisplacedOutputs = Vec::new();
            land_together(
                &outputs,
                &mut emits,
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
        None => panic!("lithia: `emit` works only in the body of a node!, while a run of it polls it"),
    }
}

/// Commits `own`, with the comparator it is compared by, and `emits` of `run` to `node`, under its write lock, unless
/// the run was superseded (spec §3.6, §7.3 item 4).
fn commit(node: &NodeRef, run: &RunControl, own: Option<(AnyValue, RunComparator)>, mut emits: Emits) {
    let header: &Header = node.header();
    let (mut own, equals): (Option<AnyValue>, Option<RunComparator>) = own.unzip();
    let mut left: DisplacedOutputs = Vec::new();
    let mut left_own: Option<DisplacedOwn> = None;
    let landed: Option<LandedOutputs> = {
        let _write: MutexGuard<'_, ()> = header.write_lock.lock();
        if !run.is_cancelled()
            && header.current_run.load(std::sync::atomic::Ordering::SeqCst) == run.id()
            && !header.is_ghost()
        {
            // Compared before any output lands, as they are with one another, so a comparator that panics leaves
            // every value as it was (spec §3.7 rule 2).
            let comparison: Option<Comparison> = own
                .as_ref()
                .zip(equals.as_ref())
                .map(|(value, equals): (&AnyValue, &RunComparator)| node.compare_own(value, equals));
            let landed: LandedOutputs = land_outputs(header, &mut emits, &mut left);
            if landed.newest.is_some() {
                run.note_stamp(landed.newest);
            }
            left_own = own
                .take()
                .zip(comparison)
                .map(|(value, comparison): (AnyValue, Comparison)| node.land_own(value, comparison, run));
            // An emit is an item, changed or not: a success, which ends `Pending` (spec §3.4).
            header.succeed(phase::PENDING);
            Some(landed)
        } else {
            None
        }
    };
    let Some(landed) = landed else {
        // Refused, so nothing took them.
        crate::engine::lifetime::drops::drop_later((own, emits), header.runtime());
        return;
    };
    if let Some(release) = left_own {
        release(header.runtime());
    }
    crate::engine::graph::outputs::release(header.outputs(), left, header.runtime());
    landed.announce(header);
}
