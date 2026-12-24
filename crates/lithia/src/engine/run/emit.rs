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
use crate::engine::graph::outputs::{AnyOutput, AnyValue, DisplacedOutputs, Emits, OutputCells};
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

/// What an emit commits to, taken out of the thread's targets before any comparator runs.
enum EmitDestination {
    Run(NodeRef, Arc<RunControl>, Option<RunComparator>),
    Creation(OutputCells, Option<Arc<dyn AnyOutput>>),
}

crate::engine::sync::thread_local! {
    /// Where the bodies being polled on this thread that may emit do, innermost last.
    static TARGETS: RefCell<Vec<EmitTarget>> = const { RefCell::new(Vec::new()) };
}

/// Directs a body's emits while it is polled or called; a body run inside another's, as a source host-node's creation
/// run is, has its own.
#[must_use = "emits are directed only while the sink lives"]
pub(crate) struct Sink(PhantomData<*const ()>);

impl Sink {
    /// Directs the emits of a run of `node` to it; those of its own value, where its body emits it, are compared by
    /// `equals`.
    pub(crate) fn run(node: NodeRef, run: Arc<RunControl>, equals: Option<RunComparator>) -> Sink {
        Sink::enter(EmitTarget::Run { node, run, equals, emitted: false })
    }

    /// Directs the emits of a source host-node's creation run to its outputs' cells, `outputs`, and those of its own
    /// value, where its body emits it, to `own`.
    pub(crate) fn creation(outputs: OutputCells, own: Option<Arc<dyn AnyOutput>>) -> Sink {
        Sink::enter(EmitTarget::Creation { outputs, own })
    }

    fn enter(target: EmitTarget) -> Sink {
        TARGETS.with(|targets: &RefCell<Vec<EmitTarget>>| targets.borrow_mut().push(target));
        Sink(PhantomData)
    }

    /// Whether the body has emitted since the sink was entered, whether or not a value changed (spec §7.3 item 4).
    pub(crate) fn emitted(&self) -> bool {
        TARGETS.with(|targets: &RefCell<Vec<EmitTarget>>| {
            matches!(targets.borrow().last(), Some(EmitTarget::Run { emitted: true, .. }))
        })
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        let left: Option<EmitTarget> = TARGETS.with(|targets: &RefCell<Vec<EmitTarget>>| targets.borrow_mut().pop());
        drop(left);
    }
}

/// Commits the values one `emit { … }` names, `own` the node's own, to the running node: a write, visible at once,
/// refused once its run is superseded, which ends a replacement run's protection (spec §3.6, §3.7 rule 2, §7.3 item 4).
#[track_caller]
pub(crate) fn emit(own: Option<AnyValue>, emits: Emits) {
    // An emit takes its node's write lock, as a write does (spec §6.1).
    crate::engine::context::assert_not_in_closure("`emit`");
    let destination: Option<EmitDestination> =
        TARGETS.with(|targets: &RefCell<Vec<EmitTarget>>| match targets.borrow_mut().last_mut()? {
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
            if let (Some(value), Some(cell)) = (own, own_cell) {
                let mut displaced: DisplacedOutputs = Vec::new();
                cell.land_any(value, &mut displaced, &|| Stamp::NONE);
                for (_, value) in displaced {
                    cell.drop_displaced(value, None);
                }
            }
            let mut displaced: DisplacedOutputs = Vec::new();
            for emit in emits {
                if let Some(cell) = outputs.get(emit.index as usize) {
                    // Before the node exists, so no reader can see it yet and no stamp is due.
                    cell.land_any(emit.value, &mut displaced, &|| Stamp::NONE);
                }
            }
            crate::engine::graph::outputs::release(&outputs, displaced, None);
        }
        None => panic!("lithia: `emit` works only in the body of a node!, while a run of it polls it"),
    }
}

/// Commits `own`, with the comparator it is compared by, and `emits` of `run` to `node`, unless the run was superseded;
/// then ends the run's protection, if it took over a superseded run's epochs, changed or not (spec §7.3 item 4).
fn commit(node: &NodeRef, run: &Arc<RunControl>, own: Option<(AnyValue, RunComparator)>, emits: Emits) {
    let header: &Header = node.header();
    let mut left: DisplacedOutputs = Vec::new();
    let mut left_own: Option<DisplacedOwn> = None;
    let mut refused: Option<(Option<AnyValue>, Emits)> = None;
    let landed: Option<LandedOutputs> = {
        let _write: MutexGuard<'_, ()> = header.write.lock();
        if !run.is_cancelled()
            && header.runs.load(std::sync::atomic::Ordering::SeqCst) == run.id()
            && !header.is_ghost()
        {
            // Compared before anything lands, so a comparator that panics leaves every value as it was.
            let own: Option<(AnyValue, Comparison)> = own.map(|(value, equals): (AnyValue, RunComparator)| {
                let comparison: Comparison = node.compare_own(&value, &equals);
                (value, comparison)
            });
            let landed: LandedOutputs = land_outputs(header, emits, &mut left);
            left_own = own.map(|(value, comparison): (AnyValue, Comparison)| node.land_own(value, comparison, run));
            // An emit is an item, changed or not: a success, which ends `Pending` (spec §3.4).
            header.succeed(phase::PENDING);
            if landed.newest.is_some() {
                run.note_stamp(landed.newest);
            }
            Some(landed)
        } else {
            refused = Some((own.map(|(value, _): (AnyValue, RunComparator)| value), emits));
            None
        }
    };
    if let Some(refused) = refused {
        crate::engine::lifetime::drops::drop_later(refused, header.runtime());
    }
    let Some(landed) = landed else {
        return;
    };
    if let Some(release) = left_own {
        release(header.runtime());
    }
    crate::engine::graph::outputs::release(header.outputs(), left, header.runtime());
    landed.announce(header);
    crate::engine::protocol::lifecycle::protect_ends(node, run);
}
