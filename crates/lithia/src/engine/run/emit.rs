// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A host-node body's emits: each `emit { … }` a write of the outputs it names, together, committed when it is made
//! (spec §3.6, §3.7 rule 2, §6.1).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::engine::graph::header::{Header, phase};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{LandedOutputs, NodeRef, land_outputs};
use crate::engine::graph::outputs::{AnyOutput, DisplacedOutputs, Emit, Emits, OutputCells, land_together};
use crate::engine::run::control::RunControl;
use crate::engine::sync::MutexGuard;

/// Where the emits of a body being polled or called go.
enum EmitTarget {
    /// A run of a host-node: each emit commits to the node, unless the run was superseded; `emitted` once one was
    /// made since the target was entered, whether or not it changed a value.
    Run { host: NodeRef, run: Arc<RunControl>, emitted: bool },
    /// A source host-node's body run at its creation, before the node exists: emits land in its outputs' cells.
    Creation(OutputCells),
}

/// The emits of one body: where they go, and how many closures that may not write the thread was inside as the body
/// started, as a source host-node made in such a closure may emit (spec §6.1).
struct DirectedEmits {
    target: EmitTarget,
    closures: u32,
}

/// What an emit commits to, taken out of the thread's targets before any comparator runs.
enum EmitDestination {
    Run(NodeRef, Arc<RunControl>),
    Creation(OutputCells),
}

crate::engine::sync::thread_local! {
    /// Where the host-node bodies being polled on this thread emit, innermost last.
    static TARGETS: RefCell<Vec<DirectedEmits>> = const { RefCell::new(Vec::new()) };
}

/// Directs a host-node body's emits while it is polled or called; a body run inside another's, as a source host-node's
/// creation run is, has its own.
#[must_use = "emits are directed only while the sink lives"]
pub(crate) struct Sink(PhantomData<*const ()>);

impl Sink {
    /// Directs the emits of a run of `host` to it.
    pub(crate) fn run(host: NodeRef, run: Arc<RunControl>) -> Sink {
        Sink::enter(EmitTarget::Run { host, run, emitted: false })
    }

    /// Directs the emits of a source host-node's creation run to its outputs' cells, `outputs`.
    pub(crate) fn creation(outputs: OutputCells) -> Sink {
        Sink::enter(EmitTarget::Creation(outputs))
    }

    fn enter(target: EmitTarget) -> Sink {
        let entered: DirectedEmits = DirectedEmits { target, closures: crate::engine::context::closure_depth() };
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().push(entered));
        Sink(PhantomData)
    }

    /// Whether the body has emitted since the sink was entered, whether or not a value changed (spec §7.3 item 4).
    pub(crate) fn emitted(&self) -> bool {
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
            matches!(targets.borrow().last(), Some(DirectedEmits { target: EmitTarget::Run { emitted: true, .. }, .. }))
        })
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        let left: Option<DirectedEmits> =
            TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| targets.borrow_mut().pop());
        drop(left);
    }
}

/// Commits the outputs one `emit { … }` names to the running host-node: a write, visible at once, refused once its run
/// is superseded (spec §3.7 rule 2, §6.1).
#[track_caller]
pub(crate) fn emit(mut emits: Emits) {
    // An emit takes its host-node's write lock, as a write does, so a closure its body entered may not emit; one the
    // host-node was made in may, as its creation run takes no lock (spec §6.1).
    let outside: u32 = TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| {
        targets.borrow().last().map_or(0, |body: &DirectedEmits| body.closures)
    });
    crate::engine::context::assert_no_closure_since(outside, "`emit`");
    let destination: Option<EmitDestination> =
        TARGETS.with(|targets: &RefCell<Vec<DirectedEmits>>| match &mut targets.borrow_mut().last_mut()?.target {
            EmitTarget::Run { host, run, emitted } => {
                *emitted = true;
                Some(EmitDestination::Run(host.clone(), run.clone()))
            }
            EmitTarget::Creation(outputs) => Some(EmitDestination::Creation(outputs.clone())),
        });
    match destination {
        Some(EmitDestination::Run(host, run)) => commit(host.header(), &run, emits),
        Some(EmitDestination::Creation(outputs)) => {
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
        }
        None => panic!("lithia: `emit` works only in the body of a node! that declares outputs"),
    }
}

/// Commits `emits` of `run` to `header`'s node, under its write lock, unless the run was superseded (spec §7.3 item 4).
fn commit(header: &Header, run: &RunControl, mut emits: Emits) {
    let mut left: DisplacedOutputs = Vec::new();
    let landed: Option<LandedOutputs> = {
        let _write: MutexGuard<'_, ()> = header.write.lock();
        if !run.is_cancelled()
            && header.runs.load(std::sync::atomic::Ordering::SeqCst) == run.id()
            && !header.is_ghost()
        {
            let landed: LandedOutputs = land_outputs(header, &mut emits, &mut left);
            // An emit is an item, changed or not: a success, which ends `Pending` (spec §3.4).
            header.succeed(phase::PENDING);
            if landed.newest.is_some() {
                run.note_stamp(landed.newest);
            }
            Some(landed)
        } else {
            None
        }
    };
    let Some(landed) = landed else {
        // Refused, so nothing took them.
        crate::engine::lifetime::drops::drop_later(emits, header.runtime());
        return;
    };
    crate::engine::graph::outputs::release(header.outputs(), left, header.runtime());
    landed.announce(header);
}
