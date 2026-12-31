// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The end of a node that is to be culled while it is at work: support keeps it, marked, until its next emission is with
//! its children, or its work is over without one (spec §10.1).

use std::sync::Arc;
use std::sync::atomic::Ordering;
#[cfg(not(lithia_loom))]
use std::time::Duration;

#[cfg(not(lithia_loom))]
use tokio::time::Instant;

use crate::engine::graph::ids::RunId;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::load::Load;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::scheduling::run_slot::RunSlot;
use crate::engine::graph::scheduling::{SchedulingLockGuard, SchedulingState};
use crate::engine::graph::visible_state::VisibleState;
use crate::engine::lifetime::constant;
use crate::engine::lifetime::last_item::LostParents;
use crate::engine::lifetime::op::{self, Operation};
use crate::engine::lifetime::support::counts::{add, count, flags_of, settle_later};
use crate::engine::lifetime::support::edges::leave_maker;
use crate::engine::lifetime::support::flags::{
    BY_CREATOR, CHANGES_ITSELF, ENDS_WITH_NEXT_EMISSION, LAST_EMISSION_OUT, SUPPORTED,
};
use crate::engine::protocol;
use crate::engine::run::control::RunControl;
use crate::engine::sync::AtomicU32;

/// Both marks of a last emission.
const MARKS: u32 = ENDS_WITH_NEXT_EMISSION | LAST_EMISSION_OUT;

/// Whether support keeps the node until its next emission only.
#[inline]
pub(crate) fn is_marked(lifetime: &Lifetime) -> bool {
    flags_of(lifetime) & ENDS_WITH_NEXT_EMISSION != 0
}

/// Whether the node's last emission is on its way to its children, or its time is over. It is final: whatever reaches the
/// node from here on finds a constant.
#[inline]
pub(super) fn last_emission_is_out(lifetime: &Lifetime) -> bool {
    flags_of(lifetime) & LAST_EMISSION_OUT != 0
}

/// Marks the last emission of a node, whose scheduling lock is held, as out, or its time as over, if it was marked to end with
/// it; whether this did so. The caller, and no other, ends the node once what it emitted is delivered.
fn mark_last_emission_out(lifetime: &Lifetime) -> bool {
    let is_the_last: bool = flags_of(lifetime) & MARKS == ENDS_WITH_NEXT_EMISSION;
    if is_the_last {
        lifetime.support_flags.fetch_or(LAST_EMISSION_OUT, Ordering::SeqCst);
    }
    is_the_last
}

/// Whether support keeps `node`, locked as `sched`, though nothing reaches it: it has yet to emit, or to end having done so.
/// One its maker replaced isn't kept: neither support nor its maker holds it.
pub(super) fn is_kept_for_its_last_emission(node: &dyn AnyNode, sched: &SchedulingState) -> bool {
    let lifetime: &Lifetime = node.lifetime();
    let flags: u32 = flags_of(lifetime);
    let is_at_work: bool = flags & SUPPORTED != 0 && (flags & LAST_EMISSION_OUT != 0 || sched.is_at_work(node));
    // Its maker holds it up, but a scoped parent that went has let go of it: it ends though it is at rest.
    let is_blocked: bool = flags & BY_CREATOR != 0 && count(&lifetime.blocking_parents) > 0;
    (is_at_work || is_blocked)
        && (lifetime.is_supportable() || lifetime.is_held())
        // A scoped one goes with its last handle, but for a change that a batch has yet to deliver.
        && (!lifetime.scoped.load(Ordering::SeqCst) || lifetime.changes_to_deliver.load(Ordering::SeqCst) > 0)
        && !node.visible_state().is_ghost()
        && !node.is_constant()
}

/// Marks `node`, locked as `sched`, to end with its next emission, or lifts that mark, as `ends` says; whether that changed
/// anything, so that its work is to look at its time.
pub(super) fn set_mark(node: &dyn AnyNode, sched: &mut SchedulingState, ends: bool) -> bool {
    let flags: &AtomicU32 = &node.lifetime().support_flags;
    let was_marked: bool = is_marked(node.lifetime());
    if ends && !was_marked {
        flags.fetch_or(ENDS_WITH_NEXT_EMISSION, Ordering::SeqCst);
    } else if !ends && was_marked {
        sched.last_emission_due_by.take();
        flags.fetch_and(!ENDS_WITH_NEXT_EMISSION, Ordering::SeqCst);
    }
    ends != was_marked
}

/// How long a node that is to be culled may go on without an emission.
#[cfg(not(lithia_loom))]
const TIME_FOR_LAST_EMISSION: Duration = Duration::from_secs(10);

/// When the time of `node` for its last emission is over, which begins now if it has not yet; none if it is not marked.
#[cfg(not(lithia_loom))]
pub(crate) fn time_ends_at(node: &NodeRef) -> Option<Instant> {
    let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
    is_marked(node.lifetime())
        .then(|| **sched.last_emission_due_by.get_or_insert_with(|| Box::new(Instant::now() + TIME_FOR_LAST_EMISSION)))
}

/// Ends the time of `node`, if it is still marked and no last emission is out, which is returned: the caller
/// ends it once this poll of its work is over.
pub(crate) fn time_is_over(node: &NodeRef) -> bool {
    let _sched: SchedulingLockGuard<'_> = node.scheduling().lock();
    mark_last_emission_out(node.lifetime())
}

/// What of a node's work is under way: each task keeps the time of a marked node, so it is told of the mark.
#[derive(Default)]
pub(super) struct WorkUnderWay {
    run: Option<Arc<RunControl>>,
    loads: Vec<Arc<Load>>,
}

impl WorkUnderWay {
    /// That of `node`, locked as `sched`.
    pub(super) fn of(node: &dyn AnyNode, sched: &SchedulingState) -> WorkUnderWay {
        let run: Option<Arc<RunControl>> = sched.run_slot().map(|slot: &RunSlot| slot.control.clone());
        let mut loads: Vec<Arc<Load>> = Vec::new();
        node.every_visible_state().for_each(|visible: &VisibleState| visible.list_loads_under_way(&mut loads));
        WorkUnderWay { run, loads }
    }

    /// Has each task look at the mark. With no lock held.
    pub(super) fn wake(self) {
        if let Some(run) = self.run {
            run.wake();
        }
        for load in self.loads {
            load.wake();
        }
    }
}

/// `run` of `node`, locked as `sched`, ended or gave the node a value of its own, through `landing` if a load brought it: marks
/// that as its last emission if it is, which is returned. The caller, and no other, ends the node once it has delivered it.
pub(crate) fn note_emission(
    node: &dyn AnyNode,
    sched: &SchedulingState,
    run: Option<RunId>,
    landing: Option<&Arc<Load>>,
) -> bool {
    // Neither a load nor a run of the node is under way, or due, beside the one that emitted.
    let is_beside_another: bool = sched.run_slot().is_some_and(|in_flight: &RunSlot| Some(in_flight.id) != run);
    is_marked(node.lifetime())
        && !is_beside_another
        && !sched.next_run_is_due(node)
        && !sched.awaits_a_load(node, landing)
        && mark_last_emission_out(node.lifetime())
}

/// Has an async source, made outside any body, count as an edge into itself until its block ends (spec §10.1).
pub(crate) fn support_until_its_block_ends(lifetime: &Lifetime) {
    lifetime.support_flags.fetch_or(CHANGES_ITSELF, Ordering::SeqCst);
    add(&lifetime.support_edges, 1);
}

/// Whether the node is looked at as its work ends: it is marked, or supports itself until then.
pub(crate) fn may_end_at_rest(lifetime: &Lifetime) -> bool {
    flags_of(lifetime) & (ENDS_WITH_NEXT_EMISSION | CHANGES_ITSELF) != 0
}

/// Looks at `node` once its work is over: one marked ends without an emission of its own, and one that supported itself, whose
/// edge goes, is settled again. With no lock held.
pub(super) fn settle_at_rest(node: &NodeRef) {
    let lifetime: &Lifetime = node.lifetime();
    let (block_ended, ends): (bool, bool) = {
        // Read under the lock: a load ends without it, so one that marks the node may have found it at work until now.
        let sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        if !may_end_at_rest(lifetime) || sched.is_at_work(node.as_node()) {
            return;
        }
        // One whose last emission is out ends as that is delivered.
        let ends: bool = mark_last_emission_out(lifetime);
        (lifetime.support_flags.fetch_and(!CHANGES_ITSELF, Ordering::SeqCst) & CHANGES_ITSELF != 0, ends)
    };
    if block_ended {
        add(&lifetime.support_edges, -1);
        settle_later(node.clone());
    }
    if ends {
        end_after_last_emission(node);
    }
}

/// Ends `node`, whose last emission is delivered: it is a constant from here on, held or not. Called by who marked that emission
/// as out, with no lock held.
pub(crate) fn end_after_last_emission(node: &NodeRef) {
    let _op: Operation = op::enter();
    let kept: Option<Box<LostParents>> = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        // Disposed of meanwhile.
        if node.visible_state().is_ghost() {
            return;
        }
        if count(&node.lifetime().blocking_parents) > 0 {
            // For good, though it lets go of the parents that block it.
            add(&node.lifetime().blocking_parents, 1);
        }
        constant::make_constant(node.as_node(), &mut sched)
    };
    leave_maker(node);
    settle_later(node.clone());
    protocol::lifecycle::retire(node);
    node.visible_state().drop_every_load().wake();
    constant::let_go_of_what_a_run_needs(node, kept);
}
