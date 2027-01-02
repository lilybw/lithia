// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Linking a new node to its parents and opening the entries they owe it (spec §7.1, §10.1).

use std::sync::Arc;

use smallvec::SmallVec;

use crate::Site;
use crate::engine::graph::chain::chain_root;
use crate::engine::graph::ids::{NodeId, Stamp};
use crate::engine::graph::node::{NodeRef, Readers};
use crate::engine::graph::parts::Edge;
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindows};
use crate::engine::graph::scheduling::entries::OpenEntry;
use crate::engine::graph::scheduling::run_slot::{FirstPollsDue, ServedPropagationWindow};
use crate::engine::graph::scheduling::waves::Wave;
use crate::engine::graph::scheduling::{SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sets::WriterSet;
use crate::engine::lifetime::constant::changes_no_more;
use crate::engine::lifetime::last_item;
use crate::engine::lifetime::support::counts::settle_now;
use crate::engine::lifetime::support::edges::count_held_reader;
use crate::engine::protocol::after_unlock::{AfterUnlock, drain};
use crate::engine::protocol::propagate::{Carry, frame, release_children};
use crate::testing::progress;

/// Links a new node to its parents and frames again the unframed writes under way at their chain
/// roots (spec §7.2, §11.4 step 7).
pub(crate) fn link(node: &NodeRef, parents: &[&NodeRef]) {
    link_entries(node, parents);
    // A join or a `batches: WHOLE` node ends its roots' cut-off; a write already under way there is
    // framed again, so this node waits for its parents in it as framing would have made it (Case N).
    let joins: bool = node.edges().len() > 1 || node.identity().shape.whole_batches();
    for parent in parents {
        let Some(root) = chain_root(parent) else {
            continue;
        };
        let waves: Vec<(Wave, Readers)> = {
            let mut guard: SchedulingLockGuard<'_> = root.scheduling().lock();
            if joins {
                guard.unframed_writes_allowed = false;
            }
            let waves: Vec<Wave> = guard.take_waves(None);
            with_readers(&mut guard, waves)
        };
        for (wave, readers) in waves {
            reframe(&root, &readers, wave);
        }
    }
}

/// Frames `wave` of `root` again, through `readers`, and releases them counted with its stamp.
pub(super) fn reframe(root: &NodeRef, readers: &Readers, wave: Wave) {
    // Settled already: nothing of the write is under way any more.
    let Some(window) = wave.under_way().filter(|window: &Arc<PropagationWindow>| window.try_open_token()) else {
        return;
    };
    let stamp: Stamp = wave.stamp;
    let mut work: AfterUnlock = AfterUnlock::default();
    frame(root.as_node(), readers, &window, &mut work);
    // The wave's list of sub-nodes said whom it reaches: any change of theirs may be the write's (spec §7.6).
    let carry: Carry<'_> = Carry { stamp, since: Stamp::NONE, uncounted: None };
    let origin: Option<&'static Site> = Some(root.identity().site);
    // The caller holds `root` until the step is drained (spec §10.1).
    release_children(root.as_node(), readers.clone(), window.id, carry, &WriterSet::new(), origin, &mut work);
    drain(&mut work);
    window.close_token();
}

/// Frames again the unframed writes of `node`'s chain root under way in `window`, which a seed on
/// `node` lands in; returns them, to release counted with the delivery's own releases.
pub(super) fn reframe_for_seed(
    node: &NodeRef,
    window: &Arc<PropagationWindow>,
    work: &mut AfterUnlock,
) -> Vec<(NodeRef, Readers, Stamp)> {
    let Some(root) = chain_root(node) else {
        return Vec::new();
    };
    let waves: Vec<(Wave, Readers)> = {
        let mut guard: SchedulingLockGuard<'_> = root.scheduling().lock();
        let waves: Vec<Wave> = guard.take_waves(Some(window.id));
        with_readers(&mut guard, waves)
    };
    let mut out: Vec<(NodeRef, Readers, Stamp)> = Vec::new();
    for (wave, readers) in waves {
        frame(root.as_node(), &readers, window, work);
        out.push((root.clone(), readers, wave.stamp));
    }
    out
}

/// Each wave with the edges its write reached: those to a sub-node it changed (spec §7.6).
fn with_readers(sched: &mut SchedulingState, waves: Vec<Wave>) -> Vec<(Wave, Readers)> {
    waves
        .into_iter()
        .map(|wave: Wave| -> (Wave, Readers) {
            let readers: Readers = sched.readers(&wave.sub_nodes);
            (wave, readers)
        })
        .collect()
}

/// Subscribes `node`'s edges to the sub-nodes of `parents` and opens its entries.
fn link_entries(node: &NodeRef, parents: &[&NodeRef]) {
    let weak: crate::engine::graph::node::WeakNodeRef = Arc::downgrade(node);
    let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
    let mut lost_a_parent: bool = false;
    let mut disposed: SmallVec<[NodeId; 1]> = SmallVec::new();
    for parent in parents {
        let edges: &[Edge] = node.edges();
        let first: usize = edges.partition_point(|edge: &Edge| edge.parent < parent.identity().id);
        let to_parent: &[Edge] = &edges[first
            ..first + edges[first..].iter().take_while(|edge: &&Edge| edge.parent == parent.identity().id).count()];
        let windows: PropagationWindows = {
            let mut parent_guard: SchedulingLockGuard<'_> = parent.scheduling().lock();
            let parent_sched: &mut SchedulingState = &mut parent_guard;
            for edge in to_parent {
                parent_sched.subscribers.insert(node.identity().id, edge.sub_node, weak.clone());
                let output: Option<u32> = edge.sub_node.output();
                lost_a_parent |= changes_no_more(parent, output);
                if parent.sub_node_is_disposed(edge.sub_node) {
                    disposed.push(parent.id_of(output));
                } else {
                    crate::engine::lifetime::support::edges::count_parent_edge(
                        node.lifetime(),
                        parent.as_node(),
                        output,
                    );
                }
            }
            // An uncounted obligation releases this node anyway; the write's wave is framed again.
            // A plain source parent has no run state: no entry, run or handover to reach this node through.
            let mut list: PropagationWindows = PropagationWindows::new();
            if let Some(runs) = parent_sched.run_state() {
                list.extend(
                    runs.entries
                        .values()
                        .filter(|entry: &&OpenEntry| entry.children_counted)
                        .map(|entry: &OpenEntry| entry.window.clone()),
                );
                let owed = |s: &&ServedPropagationWindow| !s.released && s.children_counted;
                if let Some(slot) = &runs.run_in_flight {
                    list.extend(slot.served.iter().filter(owed).map(|s: &ServedPropagationWindow| s.window.clone()));
                }
                let waiting = runs.first_polls_due.as_deref().into_iter().flat_map(|due: &FirstPollsDue| &due.served);
                list.extend(
                    runs.handover
                        .iter()
                        .chain(waiting)
                        .filter(owed)
                        .map(|s: &ServedPropagationWindow| s.window.clone()),
                );
            }
            list
        };
        for window in windows {
            let entry: &mut OpenEntry = guard.body_run_state().entries.get_or_insert_with(window.id, || {
                window.open_token();
                OpenEntry::new(window.clone())
            });
            // One release per propagation window and edge: an entry and a run owing the window release once between
            // them.
            for index in first..first + to_parent.len() {
                entry.owed_releases.ensure(index);
            }
        }
    }
    if lost_a_parent {
        // It may be a constant once it has run.
        guard.body_run_state().lost_parents.get_or_insert_default();
    }
    last_item::take_along(&mut guard, &disposed);
    // Its handle holds it, and through it its parents.
    let mut held: Vec<NodeRef> = Vec::new();
    if let Some(list) = node.lock_parents() {
        count_held_reader(node.as_node(), list.as_deref().unwrap_or_default(), 1, &mut held);
    }
    drop(guard);
    settle_now(held);
    progress::bump();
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
    let mut guard: SchedulingLockGuard<'_> = creator.scheduling().lock();
    if !node.lifetime().is_held() {
        return Standing::Free;
    }
    if node.visible_state().is_ghost() || !guard.decides(node.as_node()) {
        return Standing::Kept;
    }
    let gated: &mut Vec<(NodeId, crate::engine::graph::node::WeakNodeRef)> =
        &mut guard.creations_mut().awaiting_creator_decision;
    if !gated.iter().any(|(id, _): &(NodeId, crate::engine::graph::node::WeakNodeRef)| *id == node.identity().id) {
        gated.push((node.identity().id, Arc::downgrade(node)));
    }
    Standing::Gated
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::engine::fixtures::{derived_running, reader_with, source};
    use crate::engine::graph::scope::Scope;
    use crate::engine::graph::sub_nodes::SubNodesChanged;

    /// A write of `root` delivered without framing in a new propagation window, whose window is under way while it
    /// lives.
    fn wave_in(root: &NodeRef, window: &Arc<PropagationWindow>, stamp: Stamp) {
        root.scheduling().lock().add_wave(Wave {
            window: Arc::downgrade(window),
            id: window.id,
            stamp,
            sub_nodes: SubNodesChanged::Every,
            reframed: false,
        });
    }

    #[test]
    fn an_unframed_write_under_way_is_framed_again_for_a_reader_its_propagation_window_has_met() {
        let input: SourceHandle<u32> = source();
        let (reader, runtime): (crate::api::handle::DerivedHandle<u32>, tokio::runtime::Runtime) =
            reader_with(&input, crate::api::options::resilience::COMPLETE);
        let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
        let (root, child): (NodeRef, NodeRef) = (input.node.erased(), reader.node.erased());
        input.set(1);
        let stamp: Stamp = root.visible_state().version.load(std::sync::atomic::Ordering::SeqCst);
        child.scheduling().lock().queued = false;
        let window: Arc<PropagationWindow> = PropagationWindow::root(&Scope::new());
        // A seed landing in the propagation window takes the write's wave, and frames the reader under it.
        wave_in(&root, &window, stamp);
        let mut work: AfterUnlock = AfterUnlock::default();
        let framed: Vec<(NodeRef, Readers, Stamp)> = reframe_for_seed(&child, &window, &mut work);
        assert_eq!(framed.len(), 1);
        assert_eq!((framed[0].1.len(), framed[0].2), (1, stamp));
        assert!(
            child.scheduling().lock().body_run_state().entries.get(&window.id).is_some(),
            "the reader waits in the propagation window"
        );
        let again: Vec<(NodeRef, Readers, Stamp)> = reframe_for_seed(&child, &window, &mut work);
        assert!(again.is_empty(), "once");
        // The delivery releases it counted, as it would.
        let carry: Carry<'_> = Carry { stamp, since: Stamp::NONE, uncounted: None };
        release_children(root.as_node(), framed[0].1.clone(), window.id, carry, &WriterSet::new(), None, &mut work);
        work.spawns.clear();
        drain(&mut work);
        // A link taking the wave frames the reader again and releases it counted: it is queued to run.
        let other: Arc<PropagationWindow> = PropagationWindow::root(&Scope::new());
        wave_in(&root, &other, stamp);
        let readers: Readers = root.scheduling().readers(&SubNodesChanged::Every);
        let wave: Wave = root.scheduling().lock().take_waves(Some(other.id)).pop().expect("the wave");
        reframe(&root, &readers, wave);
        assert!(child.scheduling().lock().body_run_state().entries.get(&other.id).is_some());
        assert!(child.scheduling().lock().queued, "released with the write's stamp");
    }

    #[test]
    fn a_node_of_two_parents_ends_the_cut_off_of_their_roots_and_one_of_a_parent_does_not() {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
        let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
        let (a_node, b_node): (NodeRef, NodeRef) = (a.node.erased(), b.node.erased());
        assert!(
            a_node.scheduling().lock().unframed_writes_allowed && b_node.scheduling().lock().unframed_writes_allowed
        );
        let (one, _runtime): (crate::api::handle::DerivedHandle<u32>, tokio::runtime::Runtime) =
            reader_with(&a, crate::api::options::resilience::COMPLETE);
        assert!(a_node.scheduling().lock().unframed_writes_allowed, "a node of one parent leaves its root solo");
        let two = derived_running(
            &[crate::expand::create::node_handle_of(&a), crate::expand::create::node_handle_of(&b)],
            || 0,
            crate::api::options::Options::new(crate::api::options::Policies::new()),
        );
        assert!(
            !a_node.scheduling().lock().unframed_writes_allowed && !b_node.scheduling().lock().unframed_writes_allowed,
            "a join does not"
        );
        drop((one, two));
    }
}
