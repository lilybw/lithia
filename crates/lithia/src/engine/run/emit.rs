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
use crate::engine::graph::outputs::{DisplacedOutputs, Emits, OutputCells};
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

/// What an emit commits to, taken out of the thread's targets before any comparator runs.
enum Committing {
    Run(NodeRef, Arc<RunControl>),
    Creation(OutputCells),
}

crate::engine::sync::thread_local! {
    /// Where the host-node bodies being polled on this thread emit, innermost last.
    static TARGETS: RefCell<Vec<EmitTarget>> = const { RefCell::new(Vec::new()) };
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

/// Commits `emits`, the outputs one `emit { … }` names, to the host-node whose body is running: a write, visible to
/// every read at once, refused once its run is superseded; it ends a replacement run's protection (spec §3.7 rule 2,
/// §6.1, §7.3 item 4).
#[track_caller]
pub(crate) fn emit(emits: Emits) {
    // An emit takes its host-node's write lock, as a write does (spec §6.1).
    crate::engine::context::assert_not_in_closure("`emit`");
    let committing: Option<Committing> =
        TARGETS.with(|targets: &RefCell<Vec<EmitTarget>>| match targets.borrow_mut().last_mut()? {
            EmitTarget::Run { host, run, emitted } => {
                *emitted = true;
                Some(Committing::Run(host.clone(), run.clone()))
            }
            EmitTarget::Creation(outputs) => Some(Committing::Creation(outputs.clone())),
        });
    match committing {
        Some(Committing::Run(host, run)) => commit(&host, &run, emits),
        Some(Committing::Creation(outputs)) => {
            let mut displaced: DisplacedOutputs = Vec::new();
            for emit in emits {
                if let Some(cell) = outputs.get(emit.index as usize) {
                    // Before the node exists, so no reader can see it yet and no stamp is due.
                    cell.land_any(emit.value, &mut displaced, &|| Stamp::NONE);
                }
            }
            crate::engine::graph::outputs::release(&outputs, displaced, None);
        }
        None => panic!("lithia: `emit` works only in the body of a node! that declares outputs"),
    }
}

/// Commits `emits` of `run` to `host`, under its write lock, unless the run was superseded; then ends the run's
/// protection, if it took over a superseded run's epochs, whether or not a value changed (spec §7.3 item 4).
fn commit(host: &NodeRef, run: &Arc<RunControl>, emits: Emits) {
    let header: &Header = host.header();
    let mut left: DisplacedOutputs = Vec::new();
    let mut refused: Option<Emits> = None;
    let landed: Option<LandedOutputs> = {
        let _write: MutexGuard<'_, ()> = header.write.lock();
        if !run.is_cancelled()
            && header.runs.load(std::sync::atomic::Ordering::SeqCst) == run.id()
            && !header.is_ghost()
        {
            let landed: LandedOutputs = land_outputs(header, emits, &mut left);
            // An emit is an item, changed or not: a success, which ends `Pending` (spec §3.4).
            header.succeed(phase::PENDING);
            if landed.newest.is_some() {
                run.note_stamp(landed.newest);
            }
            Some(landed)
        } else {
            refused = Some(emits);
            None
        }
    };
    if let Some(refused) = refused {
        crate::engine::lifetime::drops::drop_later(refused, header.runtime());
    }
    let Some(landed) = landed else {
        return;
    };
    crate::engine::graph::outputs::release(header.outputs(), left, header.runtime());
    landed.announce(header);
    crate::engine::protocol::lifecycle::protect_ends(host, run);
}
