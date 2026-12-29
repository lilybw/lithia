// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Trial deletions: a support loop that lost its last anchor is let go by a local trial, Bacon and Rajan's
//! synchronous collection run on support edges (spec §10.1).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::{NodeRef, Parents, WeakNodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::support::OWED_FALL;
use crate::engine::lifetime::support::counts::{
    SelfReferenceChange, apply, flags_of, is_anchor, looped, match_self_reference, settle_later, settle_now,
    support_edges_of,
};
use crate::engine::lifetime::support::edges::counted_children;
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, CLAIMED, INFLIGHT, LOOPED, SUPPORTED};
use crate::engine::sync::{AtomicBool, Mutex, MutexGuard};

// Ages of trials, which decide which of two that meet goes on. Unique and only compared, never
// waited on, so loom need not see them.
#[allow(clippy::disallowed_types)]
static AGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A trial deletion under way: the nodes it claimed leave their settling to it (spec §10.1).
pub(crate) struct Trial {
    /// Of two trials that meet, the older goes on.
    pub(super) age: u64,
    /// Candidates younger trials handed over; `None` once it takes no more.
    pub(super) handed_candidates: Mutex<Option<Vec<NodeRef>>>,
    /// A claimed node let go of creations, or of the readers of an output, since the walk read its edges.
    pub(super) edges_lost_since_walk: AtomicBool,
    /// An increment reached a node it claimed: it lets go of nothing more and carries the increment out.
    pub(super) flagged: AtomicBool,
    /// Its claims are gone and every node it claimed is in line: the rises it was flagged by are done.
    pub(super) carried_out: AtomicBool,
}

impl Trial {
    pub(super) fn new() -> Trial {
        Trial {
            age: AGES.fetch_add(1, Ordering::Relaxed),
            handed_candidates: Mutex::new(Some(Vec::new())),
            edges_lost_since_walk: AtomicBool::new(false),
            flagged: AtomicBool::new(false),
            carried_out: AtomicBool::new(false),
        }
    }

    /// Records that a claimed node let go of creation edges the walk may have counted.
    pub(crate) fn lost_edges(&self) {
        self.edges_lost_since_walk.store(true, Ordering::SeqCst);
    }

    /// A trial for the tests of other modules.
    #[cfg(test)]
    pub(crate) fn fresh() -> Arc<Trial> {
        Arc::new(Trial::new())
    }

    /// Whether a claimed node let go of creation edges.
    #[cfg(test)]
    pub(crate) fn is_dirty(&self) -> bool {
        self.edges_lost_since_walk.load(Ordering::SeqCst)
    }
}

/// A node a trial claimed, with what it read under the node's lock.
pub(super) struct Member {
    pub(super) node: NodeRef,
    pub(super) anchored: bool,
    pub(super) edges: i64,
    /// The looped nodes its supported out-edges reach; none for an anchor, which keeps them anyway.
    pub(super) out: Vec<NodeRef>,
    /// How many of `out`, its last ones, it reaches as nodes it may write.
    pub(super) written: usize,
}

impl Member {
    /// Those of `out` whose edges `support_edges_of` counts: a disposed node counts its writers' alone.
    fn counted_out(&self) -> impl Iterator<Item = &NodeRef> {
        let written_from: usize = self.out.len() - self.written;
        self.out
            .iter()
            .enumerate()
            .filter(move |(at, after): &(usize, &NodeRef)| *at >= written_from || !after.visible_state().is_ghost())
            .map(|(_, after): (usize, &NodeRef)| after)
    }
}

pub(super) enum ClaimResult {
    Claimed(Member),
    NotEligible,
    YieldToOlder(Arc<Trial>),
}

pub(super) enum TrialOutcome {
    /// Done; flagged if an increment cut its let-go short, so its candidates are candidates again.
    Done { flagged: bool },
    /// A claimed creator let go of edges the trial counted: walk again.
    Again,
    /// An older trial holds a node it reached.
    Stopped(Arc<Trial>),
}

/// Runs trial deletions from `candidates` until none is left: each lets go of the loops that nothing
/// outside them counts, Bacon and Rajan's synchronous collection run on support edges (spec §10.1).
pub(crate) fn trials(candidates: Vec<NodeRef>) {
    let mut pending: Vec<NodeRef> = candidates;
    while !pending.is_empty() {
        let mut roots: Vec<NodeRef> = Vec::with_capacity(pending.len());
        for node in pending.drain(..) {
            let id: NodeId = node.identity().id;
            if !roots.iter().any(|known: &NodeRef| known.identity().id == id) && needs_trial(&node) {
                roots.push(node);
            }
        }
        if roots.is_empty() {
            break;
        }
        let trial: Arc<Trial> = Arc::new(Trial::new());
        let outcome: TrialOutcome = attempt(&trial, &roots);
        let handed: Vec<NodeRef> = trial.handed_candidates.lock().take().unwrap_or_default();
        pending.extend(handed);
        match outcome {
            TrialOutcome::Done { flagged: false } => {}
            TrialOutcome::Done { flagged: true } | TrialOutcome::Again => pending.extend(roots),
            TrialOutcome::Stopped(older) => {
                let mut taken: crate::engine::sync::MutexGuard<'_, Option<Vec<NodeRef>>> =
                    older.handed_candidates.lock();
                match taken.as_mut() {
                    Some(list) => list.extend(roots),
                    // It has finished: try again with a trial of its own.
                    None => pending.extend(roots),
                }
            }
        }
    }
}

/// Whether a candidate still needs a trial: supported, possibly on a loop, and counted by nothing
/// outside every loop, which costs its in-degree to check.
pub(super) fn needs_trial(node: &NodeRef) -> bool {
    let flags: u32 = flags_of(node.lifetime());
    if flags & (SUPPORTED | LOOPED) != SUPPORTED | LOOPED || is_anchor(node.as_node()) {
        return false;
    }
    let outside = |other: &NodeRef| -> bool { flags_of(other.lifetime()) & (SUPPORTED | LOOPED) != SUPPORTED | LOOPED };
    let supported = |other: &NodeRef| -> bool { flags_of(other.lifetime()) & SUPPORTED != 0 };
    if node.lock_parents().is_some_and(|parents: MutexGuard<'_, Option<Parents>>| {
        parents.as_ref().is_some_and(|parents: &Parents| {
            parents.iter().any(|p: &NodeRef| supported(p) && outside(p) && node.depends_on_a_live_part_of(p))
        })
    }) {
        return false;
    }
    if flags & BY_CREATOR != 0
        && let Some(creator) = node.lifetime().holder()
        && outside(&creator)
    {
        return false;
    }
    let mut writers: Vec<NodeRef> = Vec::new();
    node.lifetime().live_writers_into(&mut writers);
    !writers.iter().any(|w: &NodeRef| supported(w) && outside(w))
}

/// One trial from `roots`: claims the supported looped nodes they reach, subtracts the edges between
/// them, keeps what is still counted from outside and what that reaches, and lets go of the rest.
pub(super) fn attempt(trial: &Arc<Trial>, roots: &[NodeRef]) -> TrialOutcome {
    let mut members: Vec<Member> = Vec::new();
    let mut index: HashMap<NodeId, usize> = HashMap::new();
    let mut stack: Vec<NodeRef> = roots.to_vec();
    while let Some(node) = stack.pop() {
        let id: NodeId = node.identity().id;
        if index.contains_key(&id) {
            continue;
        }
        match claim(&node, trial) {
            ClaimResult::NotEligible => {}
            ClaimResult::YieldToOlder(older) => {
                release(trial, &members);
                crate::engine::diag::trial(roots.len(), members.len(), 0, true);
                return TrialOutcome::Stopped(older);
            }
            ClaimResult::Claimed(member) => {
                for after in &member.out {
                    if !index.contains_key(&after.identity().id) {
                        stack.push(after.clone());
                    }
                }
                index.insert(id, members.len());
                members.push(member);
            }
        }
    }
    let mut internal: Vec<i64> = vec![0; members.len()];
    for member in &members {
        // A claimed node disposed of since it was claimed lost its edges then, which makes the trial walk again.
        for after in member.counted_out() {
            if let Some(&at) = index.get(&after.identity().id) {
                internal[at] += 1;
            }
        }
    }
    let mut kept: Vec<bool> =
        members.iter().zip(&internal).map(|(m, inside): (&Member, &i64)| m.anchored || m.edges > *inside).collect();
    keep_reached(&members, &index, &mut kept);
    // An increment that lands on a claimed node after its count was read flags the trial instead of
    // crossing it; the counts are not read again.
    if trial.edges_lost_since_walk.load(Ordering::SeqCst) {
        release(trial, &members);
        crate::engine::diag::trial(roots.len(), members.len(), 0, false);
        return TrialOutcome::Again;
    }
    let mut reached: Vec<(NodeRef, bool)> = Vec::new();
    let mut let_go: usize = 0;
    for (member, _) in members.iter().zip(&kept).filter(|(_, kept): &(&Member, &bool)| !**kept) {
        let mut change: SelfReferenceChange = SelfReferenceChange::default();
        {
            let mut sched: SchedulingLockGuard<'_> = member.node.scheduling().lock();
            let blocks: bool = flags_of(member.node.lifetime()) & BLOCKS != 0;
            // H1 of `Lifetimes.tla`: the decrements are made before the lock is released.
            apply(&member.node, &mut sched, false, blocks, &mut reached);
            // Once a flag is up the trial lets go of nothing more.
            if flags_of(member.node.lifetime()) & SUPPORTED != 0 {
                break;
            }
            match_self_reference(&member.node, &mut change);
        }
        change.finish(member.node.as_node());
        let_go += 1;
    }
    for (node, fell) in reached {
        settle_later(node, fell);
    }
    release(trial, &members);
    let flagged: bool = trial.flagged.load(Ordering::SeqCst);
    crate::engine::diag::trial(roots.len(), members.len(), let_go, false);
    TrialOutcome::Done { flagged }
}

/// Marks kept everything a kept member reaches among the members.
pub(super) fn keep_reached(members: &[Member], index: &HashMap<NodeId, usize>, kept: &mut [bool]) {
    let mut stack: Vec<usize> = (0..members.len()).filter(|at: &usize| kept[*at]).collect();
    while let Some(at) = stack.pop() {
        for after in &members[at].out {
            if let Some(&next) = index.get(&after.identity().id)
                && !kept[next]
            {
                kept[next] = true;
                stack.push(next);
            }
        }
    }
}

/// Claims `node` for `trial` under its scheduling lock, reading its counts and out-edges there; waits
/// while a younger trial holds it, and gives way to an older one.
pub(super) fn claim(node: &NodeRef, trial: &Arc<Trial>) -> ClaimResult {
    loop {
        let mut sched: SchedulingLockGuard<'_> = node.scheduling().lock();
        match sched.claim.as_ref() {
            None => {
                if flags_of(node.lifetime()) & SUPPORTED == 0 {
                    return ClaimResult::NotEligible;
                }
                sched.claim = Some(trial.clone());
                *node.lifetime().trial.lock() = Some(trial.clone());
                // Before the counts are read: an increment after the read sees the claim and flags the trial.
                node.lifetime().support_flags.fetch_or(CLAIMED, Ordering::SeqCst);
                let anchored: bool = is_anchor(node.as_node());
                let edges: i64 = support_edges_of(node.as_node());
                let mut out: Vec<NodeRef> = Vec::new();
                let mut written: usize = 0;
                if !anchored {
                    out.extend(counted_children(node.as_node(), &mut sched));
                    out.extend(
                        sched.creations().filter(|m: &&NodeRef| flags_of(m.lifetime()) & BY_CREATOR != 0).cloned(),
                    );
                    out.retain(|after: &NodeRef| looped(after.lifetime()));
                    let read: usize = out.len();
                    if sched.registered {
                        out.extend(
                            node.write_targets()
                                .iter()
                                .filter_map(WeakNodeRef::upgrade)
                                .filter(|target: &NodeRef| looped(target.lifetime())),
                        );
                    }
                    written = out.len() - read;
                }
                return ClaimResult::Claimed(Member { node: node.clone(), anchored, edges, out, written });
            }
            Some(other) if Arc::ptr_eq(other, trial) => return ClaimResult::NotEligible,
            Some(other) if other.age < trial.age => return ClaimResult::YieldToOlder(other.clone()),
            Some(_) => {
                drop(sched);
                crate::engine::sync::yield_now();
            }
        }
    }
}

/// Marks the members a trial cut short left supported, while its claims stand: they may reach one it let go of, which is
/// raised again only once the claims are gone.
fn mark_supported(members: &[Member]) {
    for member in members {
        let lifetime: &Lifetime = member.node.lifetime();
        // Under its lock: a lift that looked below it before its mark is set would take that mark away.
        let _sched: SchedulingLockGuard<'_> = member.node.scheduling().lock();
        if flags_of(lifetime) & SUPPORTED != 0 {
            lifetime.support_flags.fetch_or(INFLIGHT, Ordering::SeqCst);
            crate::engine::lifetime::op::note_marked(Arc::downgrade(&member.node));
        }
    }
}

/// Carries out the trial: lets go of its claims, then brings every node it claimed in line with its count
/// on this thread, so a rise it was flagged by holds again what it reaches; only then are those rises done.
pub(super) fn release(trial: &Trial, members: &[Member]) {
    let let_go = |member: &Member| -> bool { flags_of(member.node.lifetime()) & SUPPORTED == 0 };
    if trial.flagged.load(Ordering::SeqCst) && members.iter().any(let_go) {
        mark_supported(members);
    }
    let mut owed: Vec<u8> = Vec::with_capacity(members.len());
    for member in members {
        let mut sched: SchedulingLockGuard<'_> = member.node.scheduling().lock();
        sched.claim = None;
        *member.node.lifetime().trial.lock() = None;
        member.node.lifetime().support_flags.fetch_and(!CLAIMED, Ordering::SeqCst);
        owed.push(std::mem::take(&mut sched.owed_to_trial));
    }
    for (member, owed) in members.iter().zip(owed) {
        settle_now(&member.node, owed & OWED_FALL != 0);
    }
    trial.carried_out.store(true, Ordering::SeqCst);
}
