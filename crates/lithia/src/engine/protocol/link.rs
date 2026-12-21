// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Linking a new node to its parents and opening the entries they owe it (spec §7.1, §10.1).

use std::sync::Arc;

use crate::Site;
use crate::access::sub_nodes::SubNodeSet;
use crate::engine::graph::epoch::{Epoch, Epochs};
use crate::engine::graph::header::{Header, chain_root};
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{Children, NodeRef};
use crate::engine::graph::sched::entries::Entry;
use crate::engine::graph::sched::run_slot::Served;
use crate::engine::graph::sched::waves::Wave;
use crate::engine::graph::sched::{Sched, SchedGuard};
use crate::engine::graph::sets::WriterSet;
use crate::engine::protocol::after_unlock::{AfterUnlock, drain};
use crate::engine::protocol::propagate::{Carry, frame, release_children};
use crate::testing::progress;

/// Links a new node to its parents and frames again the unframed writes under way at their chain
/// roots (spec §7.2, §11.4 step 7). Returns whether every parent had been torn down as a ghost.
pub(crate) fn link(node: &NodeRef, parents: &[&NodeRef]) -> bool {
    let all_closed: bool = link_entries(node, parents);
    // A join or a `batches: WHOLE` node ends its roots' cut-off; a write already under way there is
    // framed again, so this node waits for its parents in it as framing would have made it (Case N).
    let header: &Header = node.header();
    let joins: bool = header.parent_ids().len() > 1 || header.shape.whole_batches();
    for parent in parents {
        let Some(root) = chain_root(parent) else {
            continue;
        };
        let waves: Vec<(Wave, Children)> = {
            let mut guard: SchedGuard<'_> = root.header().lock_sched();
            if joins {
                guard.solo = false;
            }
            let waves: Vec<Wave> = guard.take_waves(None);
            with_readers(&mut guard, waves)
        };
        for (wave, children) in waves {
            reframe(&root, &children, wave);
        }
    }
    all_closed
}

/// Frames `wave` of `root` again, through `children`, and releases them counted with its stamp.
pub(super) fn reframe(root: &NodeRef, children: &Children, wave: Wave) {
    // Settled already: nothing of the write is under way any more.
    let Some(epoch) = wave.under_way().filter(|epoch: &Arc<Epoch>| epoch.try_open_token()) else {
        return;
    };
    let stamp: Stamp = wave.stamp;
    let mut work: AfterUnlock = AfterUnlock::default();
    frame(root.header(), children, &epoch, &mut work);
    let carry: Carry<'_> = Carry { stamp, uncounted: None };
    let origin: Option<&'static Site> = Some(root.header().site);
    // Named by id: the caller holds `root` until the step is drained (spec §10.1).
    release_children(root.header().id, children.clone(), epoch.id, carry, &WriterSet::new(), origin, &mut work);
    drain(work);
    epoch.close_token();
}

/// Frames again the unframed writes of `node`'s chain root under way in `epoch`, which a seed on
/// `node` lands in; returns them, to release counted with the delivery's own releases.
pub(super) fn reframe_for_seed(
    node: &NodeRef,
    epoch: &Arc<Epoch>,
    work: &mut AfterUnlock,
) -> Vec<(NodeRef, Children, Stamp)> {
    let Some(root) = chain_root(node) else {
        return Vec::new();
    };
    let waves: Vec<(Wave, Children)> = {
        let mut guard: SchedGuard<'_> = root.header().lock_sched();
        let waves: Vec<Wave> = guard.take_waves(Some(epoch.id));
        with_readers(&mut guard, waves)
    };
    let mut out: Vec<(NodeRef, Children, Stamp)> = Vec::new();
    for (wave, children) in waves {
        frame(root.header(), &children, epoch, work);
        out.push((root.clone(), children, wave.stamp));
    }
    out
}

/// Each wave with the subscribers its write reached: those reading a sub-node it changed (spec §7.6).
fn with_readers(sched: &mut Sched, waves: Vec<Wave>) -> Vec<(Wave, Children)> {
    waves
        .into_iter()
        .map(|wave: Wave| -> (Wave, Children) {
            let children: Children = sched.children_reading(wave.sub_nodes);
            (wave, children)
        })
        .collect()
}

/// The sub-nodes `child` reads of `parent`: those it names of a parent with sub-nodes, else all (spec §7.6).
fn reads_of(child: &Header, parent: NodeId) -> SubNodeSet {
    let read: Option<&crate::engine::graph::sub_nodes::Read> =
        child.sub_nodes.as_deref().zip(child.parent_index(parent)).and_then(
            |(sub_nodes, index): (&crate::engine::graph::sub_nodes::SubNodeRecord, usize)| {
                sub_nodes.reads.get(index)?.as_ref()
            },
        );
    read.map_or(SubNodeSet::ALL, |read: &crate::engine::graph::sub_nodes::Read| read.mask)
}

/// Subscribes `node` to `parents` and opens its entries; true if every parent was closed.
fn link_entries(node: &NodeRef, parents: &[&NodeRef]) -> bool {
    let header: &Header = node.header();
    let weak: crate::engine::graph::node::WeakNodeRef = Arc::downgrade(node);
    let mut all_closed: bool = true;
    let mut guard: SchedGuard<'_> = header.lock_sched();
    for parent in parents {
        let parent_header: &Header = parent.header();
        let epochs: Epochs = {
            let mut parent_guard: SchedGuard<'_> = parent_header.lock_sched();
            let parent_sched: &mut Sched = &mut parent_guard;
            all_closed &= parent_sched.closed;
            parent_sched.subscribers.insert(header.id, weak.clone(), reads_of(header, parent_header.id));
            crate::engine::lifetime::support::edges::linked(header, parent_header);
            // An uncounted obligation releases this node anyway; the write's wave is framed again.
            // A plain source parent has no run state: no entry, run or handover to reach this node through.
            let mut list: Epochs = Epochs::new();
            if let Some(runs) = parent_sched.run_state() {
                list.extend(
                    runs.entries
                        .values()
                        .filter(|entry: &&Entry| entry.framed)
                        .map(|entry: &Entry| entry.epoch.clone()),
                );
                let owed = |s: &&Served| !s.released && s.framed;
                if let Some(slot) = &runs.run {
                    list.extend(slot.served.iter().filter(owed).map(|s: &Served| s.epoch.clone()));
                }
                list.extend(runs.handover.iter().filter(owed).map(|s: &Served| s.epoch.clone()));
            }
            list
        };
        let Some(index) = header.parent_index(parent_header.id) else {
            continue;
        };
        for epoch in epochs {
            let entry: &mut Entry = guard.body_run_state().entries.get_or_insert_with(epoch.id, || {
                epoch.open_token();
                Entry::new(epoch.clone())
            });
            // One release per epoch: an entry and a run owing the epoch release once between them.
            entry.waiting.ensure(index);
        }
    }
    drop(guard);
    progress::bump();
    all_closed
}

/// How a created node stands with its creator when a run of its would start.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// No creator holds it: it was made outside a run, or let go of.
    Free,
    /// Its creator has decided it.
    Kept,
    /// Its creator may still replace or keep it: it waits, registered with the creator.
    Gated,
}

/// How `node` stands with `creator`; a wait is registered when gated. Locks the creator inside the
/// node's lock: creators have smaller ids, as parents do in `link`. A release landing afterwards resumes it.
pub(super) fn standing(node: &NodeRef, creator: Option<&NodeRef>) -> Standing {
    let Some(creator) = creator else {
        return Standing::Free;
    };
    let header: &Header = node.header();
    let mut guard: SchedGuard<'_> = creator.header().lock_sched();
    if !header.is_held() {
        return Standing::Free;
    }
    if header.is_ghost() || !guard.decides(header) {
        return Standing::Kept;
    }
    let gated: &mut Vec<(NodeId, crate::engine::graph::node::WeakNodeRef)> = &mut guard.creations_mut().gated;
    if !gated.iter().any(|(id, _): &(NodeId, crate::engine::graph::node::WeakNodeRef)| *id == header.id) {
        gated.push((header.id, Arc::downgrade(node)));
    }
    Standing::Gated
}
