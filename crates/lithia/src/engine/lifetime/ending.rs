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
use crate::engine::lifetime::support::counts::{
    SelfReferenceChange, add, apply, derive_support_flags, flags_of, match_self_reference, settle_later,
};
use crate::engine::lifetime::support::flags::{CHANGES_ITSELF, ENDS_WITH_NEXT_EMISSION, LAST_EMISSION_OUT, SUPPORTED};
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

/// Whether the node's last emission is on its way to its children: no run of it starts.
#[inline]
pub(crate) fn last_emission_is_out(lifetime: &Lifetime) -> bool {
    flags_of(lifetime) & LAST_EMISSION_OUT != 0
}

/// Whether support keeps `node`, locked as `sched`, though nothing reaches it: it has yet to emit, or to end having done so.
/// One its maker replaced isn't kept: neither support nor its maker holds it.
pub(super) fn is_kept_for_its_last_emission(node: &dyn AnyNode, sched: &SchedulingState) -> bool {
    let lifetime: &Lifetime = node.lifetime();
    let flags: u32 = flags_of(lifetime);
    flags & SUPPORTED != 0
        && (lifetime.is_supportable() || lifetime.is_held())
        && !lifetime.scoped.load(Ordering::SeqCst)
        && !node.runs_no_more()
        && (flags & LAST_EMISSION_OUT != 0 || sched.is_at_work(node))
}

/// Marks `node`, locked as `sched`, to end with its next emission, or lifts the marks, as `ends` says; whether that changed
/// anything, so that its work is to look at its time.
pub(super) fn set_mark(node: &dyn AnyNode, sched: &mut SchedulingState, ends: bool) -> bool {
    let flags: &AtomicU32 = &node.lifetime().support_flags;
    let was_marked: bool = is_marked(node.lifetime());
    if ends && !was_marked {
        sched.last_emission_due = Some(Box::new(LastEmissionDue::of(node, sched)));
        flags.fetch_or(ENDS_WITH_NEXT_EMISSION, Ordering::SeqCst);
    } else if !ends && was_marked {
        sched.last_emission_due = None;
        flags.fetch_and(!MARKS, Ordering::SeqCst);
    }
    ends != was_marked
}

/// What a node marked to end with its next emission is yet to do.
pub(crate) struct LastEmissionDue {
    /// The first of its runs to have read all that had reached it when it was marked: an emission of that run, or of a
    /// later one, is the last whatever has reached the node since.
    from_run: RunId,
    /// When its time is over, once a task of its work has begun it; all of them keep to it.
    #[cfg(not(lithia_loom))]
    ends_at: Option<Instant>,
}

impl LastEmissionDue {
    /// That of `node`, locked as `sched`, as it is marked.
    fn of(node: &dyn AnyNode, sched: &SchedulingState) -> LastEmissionDue {
        let newest: RunId = node.scheduling().current_run.load(Ordering::SeqCst);
        LastEmissionDue {
            from_run: if sched.next_run_is_due(node) { newest.next() } else { newest },
            #[cfg(not(lithia_loom))]
            ends_at: None,
        }
    }
}

/// How long a node that is to be culled may go on without an emission.
#[cfg(not(lithia_loom))]
const TIME_FOR_LAST_EMISSION: Duration = Duration::from_secs(10);

/// When the time of `node` for its last emission is over, which begins now if it has not yet; none if it is not marked.
#[cfg(not(lithia_loom))]
pub(crate) fn time_ends_at(node: &NodeRef) -> Option<Instant> {
    let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
    sched
        .last_emission_due
        .as_deref_mut()
        .map(|due: &mut LastEmissionDue| *due.ends_at.get_or_insert_with(|| Instant::now() + TIME_FOR_LAST_EMISSION))
}

/// Ends the time of `node`, if it is still marked, which is returned: no run of it starts, and it ends as this poll of its
/// work does. A rise that lifts the mark before that finds that it owes a run, for the one that was stopped.
pub(crate) fn time_is_over(node: &NodeRef) -> bool {
    let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
    let is_marked: bool = is_marked(node.lifetime());
    if is_marked {
        node.lifetime().support_flags.fetch_or(LAST_EMISSION_OUT, Ordering::SeqCst);
        if let Some(runs) = sched.run_state_mut() {
            runs.owes_a_run = true;
        }
    }
    is_marked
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

/// `run` of `node`, locked as `sched`, ended or gave the node a value of its own, through `landing` if a load brought it:
/// whether that is its last emission. The caller delivers it, then calls `end_if_last_emission_is_out`.
pub(crate) fn note_emission(
    node: &dyn AnyNode,
    sched: &SchedulingState,
    run: Option<RunId>,
    landing: Option<&Arc<Load>>,
) -> bool {
    let Some(due) = sched.last_emission_due.as_deref() else {
        return false;
    };
    // It awaits no other load of that run or an earlier one, and the run had read what had reached the node by the mark, or
    // no later one is due.
    let had_read_it: bool = run.is_some_and(|run: RunId| run >= due.from_run);
    let a_later_one_is_due =
        || sched.next_run_is_due(node) || sched.run_slot().is_some_and(|in_flight: &RunSlot| Some(in_flight.id) != run);
    let is_last: bool = !sched.awaits_a_load(node, landing, run) && (had_read_it || !a_later_one_is_due());
    if is_last {
        node.lifetime().support_flags.fetch_or(LAST_EMISSION_OUT, Ordering::SeqCst);
    }
    is_last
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
        let ends: bool = flags_of(lifetime) & MARKS == ENDS_WITH_NEXT_EMISSION;
        if ends {
            lifetime.support_flags.fetch_or(LAST_EMISSION_OUT, Ordering::SeqCst);
        }
        (lifetime.support_flags.fetch_and(!CHANGES_ITSELF, Ordering::SeqCst) & CHANGES_ITSELF != 0, ends)
    };
    if block_ended {
        add(&lifetime.support_edges, -1);
        settle_later(node.clone());
    }
    if ends {
        end_if_last_emission_is_out(node);
    }
}

/// Ends `node` if its last emission is out and nothing reaches it yet: support lets go of it, and it is a constant from here
/// on. Called once that emission is delivered, with no lock held.
pub(crate) fn end_if_last_emission_is_out(node: &NodeRef) {
    if !last_emission_is_out(node.lifetime()) {
        return;
    }
    let _op: Operation = op::enter();
    let mut change: SelfReferenceChange = SelfReferenceChange::default();
    let mut reached: Vec<NodeRef> = Vec::new();
    let kept: Option<Box<LostParents>> = {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        // A rise lifted both marks meanwhile, and the node lives on, or it was disposed of.
        if !last_emission_is_out(node.lifetime()) {
            return;
        }
        let (live, blocks): (bool, bool) = derive_support_flags(node.as_node());
        if !live {
            apply(node, &mut sched, (false, blocks), &mut reached);
        }
        if flags_of(node.lifetime()) & SUPPORTED != 0 {
            // Whoever counted an edge into it since lifts the marks.
            return;
        }
        if blocks {
            // For good, though it lets go of the parents that block it.
            add(&node.lifetime().blocking_parents, 1);
        }
        set_mark(node.as_node(), &mut sched, false);
        if let Some(runs) = sched.run_state_mut() {
            runs.owes_a_run = false;
        }
        match_self_reference(node, &mut change);
        constant::make_constant(node.as_node(), &mut sched)
    };
    change.finish(node.as_node());
    protocol::lifecycle::retire(node);
    node.visible_state().drop_every_load().wake();
    reached.into_iter().for_each(settle_later);
    constant::let_go_of_what_a_run_needs(node, kept);
}
