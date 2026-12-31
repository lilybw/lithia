// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Delivering a batch's writes, creations and reflows into the propagation windows it belongs to (spec §6.2, §7.1).

use std::sync::Arc;

use crate::Site;
use crate::access::sub_nodes::SubNode;
use crate::engine::context;
use crate::engine::context::{BatchTarget, Frame};
use crate::engine::graph::ids::{self, NodeId, PropagationWindowId, Stamp, WriterId};
use crate::engine::graph::node::{NodeRef, Readers};
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindowTokens, PropagationWindows};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::graph::scheduling::entries::RunReason;
use crate::engine::graph::scheduling::run_slot::{RunSlot, ServedPropagationWindow};
use crate::engine::graph::scheduling::waves::Wave;
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::lifetime::last_item;
use crate::engine::protocol::after_unlock::{AfterUnlock, drain, look_for_rest};
use crate::engine::protocol::batch::{Batch, Changed};
use crate::engine::protocol::defer::attach_defers;
use crate::engine::protocol::link::reframe_for_seed;
use crate::engine::protocol::propagate::{Carry, Seed, evaluate_ready_entries, frame, release_children, seed};
use crate::engine::run::control::RunControl;
use crate::engine::run::load::LoadOrigin;

/// Propagation windows a run serves, each with the writer set its entry carried.
pub(crate) type ServedPropagationWindows = Vec<(Arc<PropagationWindow>, WriterSet)>;

/// A node's own item delivered in a later poll: its children run in the child window.
pub(crate) struct OwnItem<'a> {
    pub(crate) node: &'a NodeRef,
    pub(crate) stamp: Stamp,
    /// It brings the changes after it, up to `stamp` (spec §7.6).
    pub(crate) since: Stamp,
}

/// Reflowed nodes and nodes that owe a run, live, each with its newest stamp; one is held inline.
pub(super) type Upgraded = smallvec::SmallVec<[(NodeRef, Stamp); 1]>;

/// Written nodes, live, each with its newest stamp and the sub-nodes its writes changed; one is held inline.
type Written = smallvec::SmallVec<[(NodeRef, Stamp, SubNodesChanged); 1]>;

/// Live nodes of `list` by id, once each, with the newest stamp recorded for each.
pub(super) fn upgrade_sorted(mut list: Vec<(crate::engine::graph::node::WeakNodeRef, NodeId, Stamp)>) -> Upgraded {
    list.sort_by_key(|(_, id, _): &(crate::engine::graph::node::WeakNodeRef, NodeId, Stamp)| *id);
    let mut out: Upgraded = Upgraded::with_capacity(list.len());
    for (weak, id, stamp) in list {
        match out.last_mut() {
            Some((last, newest)) if last.identity().id == id => *newest = (*newest).max(stamp),
            _ => {
                if let Some(node) = weak.upgrade() {
                    out.push((node, stamp));
                }
            }
        }
    }
    out
}

/// Live written nodes of `list` by id, once each, with the newest stamp and every sub-node their writes changed.
fn upgrade_writes(mut list: Changed) -> Written {
    list.sort_by_key(|(_, id, _, _): &(crate::engine::graph::node::WeakNodeRef, NodeId, Stamp, SubNodesChanged)| *id);
    let mut out: Written = Written::with_capacity(list.len());
    for (weak, id, stamp, sub_nodes) in list {
        match out.last_mut() {
            Some((last, newest, changed)) if last.identity().id == id => {
                *newest = (*newest).max(stamp);
                *changed = std::mem::replace(changed, SubNodesChanged::Every).union(sub_nodes);
            }
            _ => {
                if let Some(node) = weak.upgrade() {
                    out.push((node, stamp, sub_nodes));
                }
            }
        }
    }
    out
}

pub(super) fn upgrade_nodes(list: Vec<crate::engine::graph::node::WeakNodeRef>) -> Vec<NodeRef> {
    let mut out: Vec<NodeRef> =
        list.into_iter().filter_map(|weak: crate::engine::graph::node::WeakNodeRef| weak.upgrade()).collect();
    out.sort_by_key(|node: &NodeRef| node.identity().id);
    out.dedup_by_key(|node: &mut NodeRef| node.identity().id);
    out
}

/// How a delivery frames its writes, by the propagation windows it delivers into.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Framing {
    /// Propagation windows under way: every write is framed, and a seed frames again the unframed writes it lands
    /// under.
    Served,
    /// New propagation windows: every write is framed.
    Fresh,
    /// A new root window of writes alone: a write to a root whose region is solo goes unframed.
    CutOff,
}

/// The edges to the sub-nodes of a written node that `sub_nodes` lists, and whether its write goes unframed: a solo
/// region's root, written in a new root window, registers the wave in the same lock section (spec §7.2, Framing; §7.6).
fn written_readers(
    node: &NodeRef,
    window: &Arc<PropagationWindow>,
    stamp: Stamp,
    sub_nodes: &SubNodesChanged,
    framing: Framing,
) -> (Readers, bool) {
    let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
    let unframed: bool = framing == Framing::CutOff && guard.unframed_writes_allowed;
    if unframed {
        let wave: Wave = Wave {
            window: Arc::downgrade(window),
            id: window.id,
            stamp,
            sub_nodes: sub_nodes.clone(),
            reframed: false,
        };
        guard.add_wave(wave);
    }
    (guard.readers(sub_nodes), unframed)
}

/// Whether a reflow reruns `node`: a derived node does, but not from its own body, where it is in
/// the chain and only its children rerun, as for a source (spec §7.4, Case W).
fn reruns_on_reflow(node: &NodeRef, writer: Option<WriterId>) -> bool {
    node.is_derived() && writer != Some(node.identity().writer)
}

/// Delivers a batch into `targets`, windows with their base writer sets, to which its writes add `writer` and its
/// creations don't (spec §7.1, §7.4); tokens of the windows it lets go of, for the caller to close.
pub(crate) fn deliver_into(
    batch: Batch,
    targets: &[(Arc<PropagationWindow>, WriterSet)],
    writer: Option<WriterId>,
    own: Option<OwnItem<'_>>,
) -> PropagationWindowTokens {
    deliver_framed(batch, targets, writer, own, Framing::Served)
}

/// Delivers a node's `item` into `windows`, with nothing beside it.
pub(super) fn deliver_item(windows: &ServedPropagationWindows, item: OwnItem<'_>) {
    deliver_framed(Batch::default(), windows, None, Some(item), Framing::Served).close();
}

/// Like `deliver_into`, framing as `framing` says.
fn deliver_framed(
    batch: Batch,
    targets: &[(Arc<PropagationWindow>, WriterSet)],
    writer: Option<WriterId>,
    own: Option<OwnItem<'_>>,
    framing: Framing,
) -> PropagationWindowTokens {
    if batch.is_empty() && own.is_none() {
        return PropagationWindowTokens::new();
    }
    // Kept until this returns, with every change on its way.
    let Batch {
        writes,
        reflows,
        creations,
        refreshes,
        owed_runs,
        lost_parents,
        defers,
        kept: _kept,
        held: held_windows,
    }: Batch = batch;
    // A batch that seeds anything frames its writes, so no seed lands in a region going unframed.
    let seeds: bool = !(reflows.is_empty()
        && creations.is_empty()
        && refreshes.is_empty()
        && owed_runs.is_empty()
        && lost_parents.is_empty());
    let framing: Framing = if seeds && framing == Framing::CutOff { Framing::Fresh } else { framing };
    let mut writes: Written = upgrade_writes(writes);
    // A written node stabilizes a changed state or error with its release (spec §7.6, State and error stamps). A plain
    // source is `Ready`, with no error, but for what a load brought from outside changes: a write that ends neither a wait
    // nor a failure stabilizes nothing, and each but one that begins or ends a failure reaches the readers of what it
    // changed alone. Any other node's write stabilizes, and
    // reaches every edge.
    // What each release brings the changes after (spec §7.6), so a reader of what a write left alone, which every
    // edge's release visits too, takes no older change.
    let mut since: smallvec::SmallVec<[Stamp; 1]> = smallvec::smallvec![Stamp::NONE; writes.len()];
    for ((node, stamp, sub_nodes), since) in writes.iter_mut().zip(&mut since) {
        let oldest_value: Option<Stamp> = sub_nodes.values().map(|value: SubNode| node.sub_node_stamp(value)).min();
        if node.has_body() || sub_nodes.names_a_state() {
            // The changes from the first value the write changed on, or, where it changed a state alone, from now on.
            *since = oldest_value.map_or_else(ids::now, Stamp::before);
            if node.stabilize().is_some() {
                node.wake_state_streams();
            }
            // A stabilization on another thread, such as a run's end with nothing left to release, may have stabilized
            // the write's change first: the release carries the newest stabilized stamp, which that stabilization set
            // before letting go of it.
            *stamp = (*stamp).max(node.stabilized_stamp());
        }
        if sub_nodes.names_an_error() {
            // Every child looks at a failure that began or ended, whatever it reads (spec §9.2).
            *sub_nodes = SubNodesChanged::Every;
        } else if node.has_body() {
            // A write that changed no value, as `load` is at its call, releases no reader of one.
            *sub_nodes = if oldest_value.is_some() { SubNodesChanged::Every } else { SubNodesChanged::EveryState };
        }
    }
    // Rare, so kept in a plain list; the live ones are held inline.
    let reflows: Upgraded = upgrade_sorted(reflows);
    let creations: Vec<NodeRef> = upgrade_nodes(creations);
    let refreshes: Vec<NodeRef> = upgrade_nodes(refreshes);
    let owed_runs: Upgraded = upgrade_sorted(owed_runs);
    for (child, _, _) in &lost_parents {
        if let Some(child) = child.upgrade() {
            last_item::delivered(&child);
        }
    }
    let lost_parents: Upgraded = upgrade_sorted(lost_parents);
    let mut work: AfterUnlock = AfterUnlock::default();
    if let Some(writer) = writer {
        for (window, _) in targets {
            for node in writes.iter().map(|(node, _, _): &(NodeRef, Stamp, SubNodesChanged)| node) {
                window.log_write(writer, node.identity().id);
            }
            for (node, _) in &reflows {
                window.log_write(writer, node.identity().id);
            }
        }
    }

    // Framing: the whole downstream region opens its entries before anything is released, unless a
    // write goes unframed. Each written node's release reaches the subscribers its framing counted,
    // or that it read as it registered its wave, in the same order (spec §7.2, §11.4 step 4).
    // Most deliveries count one written node's children, held inline.
    let mut counted: smallvec::SmallVec<[(Readers, bool); 1]> = smallvec::SmallVec::new();
    let mut reframed: Vec<(NodeRef, Readers, Stamp, Arc<PropagationWindow>)> = Vec::new();
    // Entries the seeds hold until their nodes are evaluated, their children framed (spec §7.2, Framing).
    let mut held: Vec<(NodeId, PropagationWindowId)> = Vec::new();
    for (window, base) in targets {
        let chain: WriterSet = base.with(writer);
        let seed_writers: WriterSet = base.without(writer);
        let mut seeded = |node: &NodeRef, work: &mut AfterUnlock| {
            // A seed under an unframed write waits for it as framing would have made it (Case N).
            if framing == Framing::Served {
                for (root, readers, stamp) in reframe_for_seed(node, window, work) {
                    reframed.push((root, readers, stamp, window.clone()));
                }
            }
        };
        let mut note = |node: &NodeRef, holds: bool| {
            if holds {
                held.push((node.identity().id, window.id));
            }
        };
        for node in &creations {
            note(node, seed(node, window, &seed_writers, Seed::First, &mut work));
            seeded(node, &mut work);
        }
        for node in &refreshes {
            // A reclaimed node reruns on new captures, seeded like a creation.
            note(node, seed(node, window, &seed_writers, Seed::Rerun, &mut work));
            seeded(node, &mut work);
        }
        for (node, stamp) in &owed_runs {
            // The input of the run it declined; one started since it was reached again has seen it.
            let missed: Seed = Seed::WaitingInput(*stamp, RunReason::empty());
            note(node, seed(node, window, &seed_writers, missed, &mut work));
            seeded(node, &mut work);
        }
        for (node, newest) in &lost_parents {
            // No writer's change: one that hasn't run on the parent's last change does, and one its parents fail fails.
            let lost: Seed = Seed::WaitingInput(*newest, RunReason::empty());
            note(node, seed(node, window, &WriterSet::new(), lost, &mut work));
            seeded(node, &mut work);
        }
        for (node, stamp, sub_nodes) in &writes {
            let (readers, unframed): (Readers, bool) = written_readers(node, window, *stamp, sub_nodes, framing);
            if !unframed {
                frame(node.as_node(), &readers, window, &mut work);
            }
            counted.push((readers, !unframed));
        }
        for (node, stamp) in &reflows {
            if reruns_on_reflow(node, writer) {
                note(node, seed(node, window, &chain, Seed::Reflow(*stamp), &mut work));
                seeded(node, &mut work);
            } else {
                let readers: Readers = node.scheduling().readers(&SubNodesChanged::Every);
                frame(node.as_node(), &readers, window, &mut work);
                counted.push((readers, true));
            }
        }
        if let Some(item) = &own {
            let readers: Readers = item.node.scheduling().readers(&SubNodesChanged::Every);
            frame(item.node.as_node(), &readers, window, &mut work);
            counted.push((readers, true));
        }
    }

    // Releases.
    let mut counted: smallvec::IntoIter<[(Readers, bool); 1]> = counted.into_iter();
    for (window, base) in targets {
        let chain: WriterSet = base.with(writer);
        for ((node, stamp, _), since) in writes.iter().zip(&since) {
            let (readers, framed): (Readers, bool) = counted.next().unwrap_or_default();
            // Unframed, the release holds its propagation window, to open the entries its change needs (spec §7.2).
            let carry: Carry<'_> = Carry { stamp: *stamp, since: *since, uncounted: (!framed).then_some(window) };
            release_children(node.as_node(), readers, window.id, carry, &chain, Some(node.identity().site), &mut work);
        }
        for (node, stamp) in &reflows {
            if !reruns_on_reflow(node, writer) {
                let (readers, _): (Readers, bool) = counted.next().unwrap_or_default();
                let carry: Carry<'_> = Carry { stamp: *stamp, since: *stamp, uncounted: None };
                release_children(
                    node.as_node(),
                    readers,
                    window.id,
                    carry,
                    &chain,
                    Some(node.identity().site),
                    &mut work,
                );
            }
        }
        if let Some(item) = &own {
            let (readers, _): (Readers, bool) = counted.next().unwrap_or_default();
            let carry: Carry<'_> = Carry { stamp: item.stamp, since: item.since, uncounted: None };
            release_children(item.node.as_node(), readers, window.id, carry, base, None, &mut work);
        }
    }
    // The root of an unframed write a seed landed under releases again, counted, with its stamp; an
    // outside batch's writer set is empty.
    for (root, readers, stamp, window) in reframed {
        let carry: Carry<'_> = Carry { stamp, since: Stamp::NONE, uncounted: None };
        let origin: Option<&'static Site> = Some(root.identity().site);
        // `root` is held until the step's drain, in `drop_after_unlock` (spec §10.1).
        release_children(root.as_node(), readers, window.id, carry, &WriterSet::new(), origin, &mut work);
        work.drop_after_unlock.push(root);
    }
    for node in creations.iter().chain(refreshes.iter()) {
        evaluate_ready_entries(node, &held, &mut work);
    }
    for (node, _) in &reflows {
        if reruns_on_reflow(node, writer) {
            evaluate_ready_entries(node, &held, &mut work);
        }
    }
    for (node, _) in &owed_runs {
        evaluate_ready_entries(node, &held, &mut work);
    }
    for (node, _) in &lost_parents {
        evaluate_ready_entries(node, &held, &mut work);
        look_for_rest(node, &node.scheduling().lock(), &mut work);
    }
    if !defers.is_empty() {
        let windows: PropagationWindows =
            targets.iter().map(|(window, _): &(Arc<PropagationWindow>, WriterSet)| window.clone()).collect();
        attach_defers(windows, defers);
    }
    // Each held until the drain only if it is the last reference, so a write that frees nothing
    // allocates nothing to hold it (spec §10.1).
    for (node, _, _) in writes {
        work.drop_after_unlock(node);
    }
    for (node, _) in reflows.into_iter().chain(owed_runs).chain(lost_parents) {
        work.drop_after_unlock(node);
    }
    for node in creations.into_iter().chain(refreshes) {
        work.drop_after_unlock(node);
    }
    drain(&mut work);
    held_windows.bring_what_took_its_place(writer)
}

/// Delivers an outside batch as a new root window of `scope`, with an empty writer set.
pub(crate) fn deliver_outside(batch: Batch, scope: &Arc<Scope>) {
    deliver_returning_guard_token(batch, scope).close();
}

/// Like `deliver_outside`, but hands the propagation window's guard token back to the caller.
pub(crate) fn deliver_returning_guard_token(batch: Batch, scope: &Arc<Scope>) -> PropagationWindowTokens {
    let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
    if batch.is_empty() {
        return tokens;
    }
    let window: Arc<PropagationWindow> = PropagationWindow::root(scope);
    scope.set_last(&window);
    tokens.append(deliver_framed(batch, &[(window.clone(), WriterSet::new())], None, None, Framing::CutOff));
    tokens.push(window);
    tokens
}

/// Delivers a poll's batch, with the node's item if it has a stamp, once the run is no longer the node's: as a new root
/// window of `scope`, whose guard token the caller closes.
pub(crate) fn deliver_after_the_run(
    node: &NodeRef,
    batch: Batch,
    own_stamp: Stamp,
    since: Stamp,
    scope: &Arc<Scope>,
) -> PropagationWindowTokens {
    if !own_stamp.is_some() {
        return deliver_returning_guard_token(batch, scope);
    }
    let window: Arc<PropagationWindow> = PropagationWindow::root(scope);
    scope.set_last(&window);
    let own: OwnItem<'_> = OwnItem { node, stamp: own_stamp, since };
    let into: [(Arc<PropagationWindow>, WriterSet); 1] = [(window.clone(), WriterSet::new())];
    let mut tokens: PropagationWindowTokens = deliver_framed(batch, &into, None, Some(own), Framing::Fresh);
    tokens.push(window);
    tokens
}

/// Delivers a run's later batch, with the node's item if it has a stamp or the node failed, into those `opened` for the
/// poll or a child of each window it serves; returns those it opened, whose guard tokens the caller closes.
pub(crate) fn deliver_children(
    node: &NodeRef,
    served: &[(Arc<PropagationWindow>, WriterSet)],
    opened: &ServedPropagationWindows,
    batch: Batch,
    own_stamp: Stamp,
    since: Stamp,
    failed: bool,
) -> PropagationWindowTokens {
    // A failure reaches the children as an item that changed nothing: each checks its resilience.
    let own: Option<OwnItem<'_>> = (own_stamp.is_some() || failed).then_some(OwnItem { node, stamp: own_stamp, since });
    if opened.is_empty() {
        return deliver_in_children(served, batch, Some(node.identity().writer), own);
    }
    deliver_into(batch, opened, Some(node.identity().writer), own)
}

/// Delivers what the code of a load wrote in a child of each window the load was made in, with their writers, or in a
/// window of its own if made outside every run (spec §7.3 item 3, §7.4).
pub(crate) fn deliver_for_load(origin: &LoadOrigin, batch: Batch) -> PropagationWindowTokens {
    if origin.windows.is_empty() {
        return deliver_returning_guard_token(batch, &origin.scope);
    }
    deliver_in_children(&origin.windows, batch, origin.writer, None)
}

/// Opens a child of each window of `served`, with its writers; each holds its guard token, for the caller to close.
pub(crate) fn child_windows(
    served: &[(Arc<PropagationWindow>, WriterSet)],
) -> (ServedPropagationWindows, PropagationWindowTokens) {
    let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
    let open = |(window, writers): &(Arc<PropagationWindow>, WriterSet)| -> (Arc<PropagationWindow>, WriterSet) {
        let child: Arc<PropagationWindow> = PropagationWindow::child(window);
        tokens.push(child.clone());
        (child, writers.clone())
    };
    (served.iter().map(open).collect(), tokens)
}

/// The windows a poll of `run` gives its items to, each with a token for the caller to close; none once the node's run
/// is another. Counts one first poll due, till the loads it hands over count their own (spec §7.2).
pub(crate) fn windows_of_a_poll(
    node: &NodeRef,
    run: &RunControl,
) -> (ServedPropagationWindows, PropagationWindowTokens) {
    let first: bool = !run.first_release_done();
    let mut windows: ServedPropagationWindows = ServedPropagationWindows::new();
    let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
    let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
    guard.body_run_state().first_polls_due.get_or_insert_default().count += 1;
    // At the run's first poll the windows it serves, or a child of one an earlier run released; later a child of each.
    let slot: Option<&RunSlot> = guard.run_slot().filter(|slot: &&RunSlot| slot.id == run.id());
    for record in slot.into_iter().flat_map(|slot: &RunSlot| &slot.served) {
        let window: Arc<PropagationWindow> = if first && !record.released {
            record.window.open_token();
            record.window.clone()
        } else {
            PropagationWindow::child(&record.window)
        };
        tokens.push(window.clone());
        windows.push((window, record.writers.clone()));
    }
    (windows, tokens)
}

/// Delivers `batch`, `writer`'s, and its item as one child window for each of `served`; they still hold their guard
/// token, which the caller closes.
fn deliver_in_children(
    served: &[(Arc<PropagationWindow>, WriterSet)],
    batch: Batch,
    writer: Option<WriterId>,
    own: Option<OwnItem<'_>>,
) -> PropagationWindowTokens {
    if batch.is_empty() && own.is_none() {
        return PropagationWindowTokens::new();
    }
    let (children, mut tokens): (ServedPropagationWindows, PropagationWindowTokens) = child_windows(served);
    tokens.append(deliver_framed(batch, &children, writer, own, Framing::Fresh));
    tokens
}

/// Takes the current frame's pending batch and target; outside lithia tasks, there is neither.
pub(crate) fn take_pending() -> Option<(Batch, BatchTarget)> {
    context::with_frame(|frame: Option<&Frame>| frame.map(|frame: &Frame| (frame.take_batch(), frame.target.clone())))
}

/// Delivers `batch` for `target`, returning the child windows it opened for a run in flight.
pub(crate) fn deliver(target: &BatchTarget, batch: Batch) -> PropagationWindows {
    match target {
        BatchTarget::Scope(scope) => {
            deliver_outside(batch, scope);
            PropagationWindows::new()
        }
        BatchTarget::Run(run) => deliver_for_run(run, batch),
        BatchTarget::Load(origin) => {
            let tokens: PropagationWindowTokens = deliver_for_load(origin, batch);
            let windows: PropagationWindows = tokens.windows();
            tokens.close();
            windows
        }
    }
}

/// The propagation windows a run serves, with their writer sets, while its node has it as its run, superseded or not.
pub(crate) fn served_by(run: &Arc<RunControl>) -> Option<(NodeRef, ServedPropagationWindows)> {
    let node: NodeRef = run.node.upgrade()?;
    let served: Option<ServedPropagationWindows> = {
        let guard: SchedulingLockGuard<'_> = node.scheduling().lock();
        guard.run_slot().filter(|slot: &&RunSlot| slot.id == run.id()).map(|slot: &RunSlot| {
            slot.served.iter().map(|s: &ServedPropagationWindow| (s.window.clone(), s.writers.clone())).collect()
        })
    };
    served.map(|served: ServedPropagationWindows| (node, served))
}

/// Delivers a run's batch as child windows while it is in flight, else as an outside batch.
fn deliver_for_run(run: &Arc<RunControl>, batch: Batch) -> PropagationWindows {
    match served_by(run).filter(|_: &(NodeRef, ServedPropagationWindows)| !run.is_cancelled()) {
        Some((node, served)) => {
            let tokens: PropagationWindowTokens =
                deliver_children(&node, &served, &Vec::new(), batch, Stamp::NONE, Stamp::NONE, false);
            drop(node);
            let windows: PropagationWindows = tokens.windows();
            tokens.close();
            windows
        }
        None => {
            deliver_outside(batch, &run.scope());
            PropagationWindows::new()
        }
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::engine::fixtures::source;
    use crate::engine::graph::ids::next_stamp;
    use crate::engine::graph::node::WeakNodeRef;

    #[test]
    fn upgraded_nodes_are_live_ones_once_each_by_id_with_their_newest_stamp() {
        let (handle_a, handle_b, handle_gone): (crate::api::handle::SourceHandle<u32>, _, _) =
            (source(), source(), source());
        let (a, b, gone): (NodeRef, NodeRef, NodeRef) =
            (handle_a.node.erased(), handle_b.node.erased(), handle_gone.node.erased());
        let (first, second, third): (Stamp, Stamp, Stamp) = (next_stamp(), next_stamp(), next_stamp());
        let weak_gone: WeakNodeRef = Arc::downgrade(&gone);
        let gone_id: NodeId = gone.identity().id;
        drop((gone, handle_gone));
        let entries: Vec<(WeakNodeRef, NodeId, Stamp)> = vec![
            (Arc::downgrade(&b), b.identity().id, second),
            (Arc::downgrade(&a), a.identity().id, third),
            (weak_gone, gone_id, first),
            (Arc::downgrade(&a), a.identity().id, first),
            (Arc::downgrade(&b), b.identity().id, first),
        ];
        let up: Upgraded = upgrade_sorted(entries);
        let seen: Vec<(NodeId, Stamp)> =
            up.iter().map(|(node, newest): &(NodeRef, Stamp)| (node.identity().id, *newest)).collect();
        assert_eq!(seen, vec![(a.identity().id, third), (b.identity().id, second)]);
    }

    #[test]
    fn written_nodes_are_live_ones_once_each_with_the_newest_stamp_and_every_sub_node_changed() {
        let (handle_a, handle_b, handle_gone): (crate::api::handle::SourceHandle<u32>, _, _) =
            (source(), source(), source());
        let (a, b, gone): (NodeRef, NodeRef, NodeRef) =
            (handle_a.node.erased(), handle_b.node.erased(), handle_gone.node.erased());
        let (first, second): (Stamp, Stamp) = (next_stamp(), next_stamp());
        let (one, two): (SubNodesChanged, SubNodesChanged) =
            (SubNodesChanged::one(SubNode::part_at(0)), SubNodesChanged::one(SubNode::STATE));
        let weak_gone: WeakNodeRef = Arc::downgrade(&gone);
        let gone_id: NodeId = gone.identity().id;
        drop((gone, handle_gone));
        let changed: Changed = smallvec::smallvec![
            (Arc::downgrade(&b), b.identity().id, first, one.clone()),
            (Arc::downgrade(&a), a.identity().id, second, one.clone()),
            (weak_gone, gone_id, first, one.clone()),
            (Arc::downgrade(&a), a.identity().id, first, two.clone()),
        ];
        let up: Written = upgrade_writes(changed);
        let seen: Vec<(NodeId, Stamp, SubNodesChanged)> = up
            .iter()
            .map(|(node, newest, sub_nodes): &(NodeRef, Stamp, SubNodesChanged)| {
                (node.identity().id, *newest, sub_nodes.clone())
            })
            .collect();
        assert_eq!(seen, vec![(a.identity().id, second, one.clone().union(two)), (b.identity().id, first, one)]);
    }
}
