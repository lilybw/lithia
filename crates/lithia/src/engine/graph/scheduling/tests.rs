// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::cell::Cell;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Site;
use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::{NodeId, PropagationWindowId, RunId, Stamp};
use crate::engine::graph::load::{Load, LoadOwner};
use crate::engine::graph::node::{Children, NodeRef, Readers, WeakNodeRef};
use crate::engine::graph::propagation_window::PropagationWindow;
use crate::engine::graph::scheduling::entries::{OpenEntriesByPropagationWindow, OpenEntry, RunReason};
use crate::engine::graph::scheduling::run_slot::{RunSlot, ServedList, ServedPropagationWindow, merge_served};
use crate::engine::graph::scheduling::subscribers::{Subscribers, Subscription};
use crate::engine::graph::scheduling::waves::Wave;
use crate::engine::graph::scheduling::{LetGo, SchedulingState};
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::run::control::RunControl;

std::thread_local! {
    /// Checks of a wave's propagation window on this thread.
    pub(super) static CHECKS: Cell<usize> = const { Cell::new(0) };
}

/// A node's scheduling state with a run part, as a derived node's, on its own.
fn new_sched() -> Box<SchedulingState> {
    SchedulingState::with_run_state()
}

fn checks() -> usize {
    CHECKS.with(Cell::get)
}

/// Lists the waves of `count` writes whose propagation windows stay under way until the caller closes them.
fn written(sched: &mut SchedulingState, scope: &Arc<Scope>, count: usize) -> Vec<Arc<PropagationWindow>> {
    let windows: Vec<Arc<PropagationWindow>> = (0..count).map(|_: usize| PropagationWindow::root(scope)).collect();
    for window in &windows {
        sched.add_wave(Wave {
            window: Arc::downgrade(window),
            id: window.id,
            stamp: Stamp::NONE,
            sub_nodes: SubNodesChanged::Every,
            reframed: false,
        });
    }
    windows
}

#[test]
fn a_burst_of_unframed_writes_checks_each_wave_a_few_times() {
    const WRITES: usize = 2_000;
    let scope: Arc<Scope> = Scope::new();
    let mut sched: Box<SchedulingState> = new_sched();
    // No run has caught up: every propagation window is under way.
    let before: usize = checks();
    let windows: Vec<Arc<PropagationWindow>> = written(&mut sched, &scope, WRITES);
    let spent: usize = checks() - before;
    assert!(spent <= 4 * WRITES, "{spent} checks for {WRITES} writes");
    assert_eq!(sched.waves().len(), WRITES, "a wave under way went");
    // A seed takes its propagation window's wave, a link every other one; each once, and listed while under way.
    assert_eq!(sched.take_waves(Some(windows[WRITES / 2].id)).len(), 1);
    assert_eq!(sched.take_waves(None).len(), WRITES - 1);
    assert!(sched.take_waves(None).is_empty());
    assert_eq!(sched.waves().len(), WRITES, "a wave taken went while under way");
    // Settled, they go at the next write.
    for window in &windows {
        window.close_token();
    }
    let last: Vec<Arc<PropagationWindow>> = written(&mut sched, &scope, 1);
    assert_eq!(sched.waves().len(), 1);
    last[0].close_token();
    assert!(scope.is_settled());
}

#[test]
fn settled_waves_behind_one_under_way_go() {
    let scope: Arc<Scope> = Scope::new();
    let mut sched: Box<SchedulingState> = new_sched();
    let stuck: Vec<Arc<PropagationWindow>> = written(&mut sched, &scope, 1);
    for _ in 0..1_000 {
        written(&mut sched, &scope, 1)[0].close_token();
    }
    assert!(sched.waves().len() <= 8, "{} waves listed", sched.waves().len());
    assert!(sched.waves()[0].under_way().is_some_and(|window: Arc<PropagationWindow>| Arc::ptr_eq(&window, &stuck[0])));
    stuck[0].close_token();
    assert!(scope.is_settled());
}

fn dangling() -> WeakNodeRef {
    crate::engine::graph::node::dangling()
}

/// The ids the list holds, once per edge, removed ones not yet dropped included.
fn ids(subscribers: &Subscribers) -> Vec<NodeId> {
    subscribers.list.iter().map(|(key, _): &(Subscription, Option<WeakNodeRef>)| key.child).collect()
}

#[test]
fn subscribers_freed_in_any_order_leave_a_short_list() {
    const COUNT: usize = 1_000;
    let mut subscribers: Subscribers = Subscribers::new();
    let ids: Vec<NodeId> = (0..COUNT).map(|_: usize| crate::engine::graph::ids::next_node_id()).collect();
    for id in &ids {
        subscribers.insert(*id, SubNode::NODE, dangling());
    }
    // Every other one, from the end: marked, and compacted before marks outnumber the rest.
    for id in ids.iter().rev().step_by(2) {
        assert!(subscribers.remove(*id));
        assert!(subscribers.removed * 2 < subscribers.list.len().max(1));
    }
    assert!(!subscribers.remove(ids[COUNT - 1]), "removed twice");
    assert!(subscribers.list.len() <= COUNT, "{} entries", subscribers.list.len());
    // A removed id linked again takes its place back.
    subscribers.insert(ids[COUNT - 1], SubNode::NODE, dangling());
    assert!(subscribers.remove(ids[COUNT - 1]));
    assert!(!subscribers.is_empty());
    // Freed children are pruned as the live ones are taken.
    assert!(subscribers.live().is_empty());
    assert!(subscribers.is_empty() && subscribers.list.is_empty());
}

#[test]
fn a_change_visits_only_the_edges_to_the_sub_nodes_it_changed() {
    let mut subscribers: Subscribers = Subscribers::new();
    let [a, b, c, d]: [NodeId; 4] = std::array::from_fn(|_: usize| crate::engine::graph::ids::next_node_id());
    let (first, second): (SubNode, SubNode) = (SubNode::part_at(0), SubNode::part_at(1));
    subscribers.insert(a, first, dangling());
    subscribers.insert(b, second, dangling());
    subscribers.insert(c, first, dangling());
    subscribers.insert(c, second, dangling());
    subscribers.insert(d, second, dangling());
    assert!(subscribers.remove(d) && ids(&subscribers).contains(&d), "marked, not yet dropped");
    // Visiting prunes a freed child's edges; an edge to an unchanged sub-node is not visited, so it stays;
    // a removed one goes in the same walk.
    assert!(subscribers.reading(&SubNodesChanged::one(first)).is_empty());
    assert_eq!(ids(&subscribers), vec![b, c]);
    assert!(!subscribers.is_empty());
    assert!(subscribers.live().is_empty() && subscribers.is_empty());
}

#[test]
fn a_child_reading_several_sub_nodes_has_an_edge_to_each_and_is_one_child() {
    use crate::api::handle::Readable;
    let node: crate::api::handle::SourceHandle<u32> = source();
    let strong: NodeRef = node.__lithia_node().node;
    let mut subscribers: Subscribers = Subscribers::new();
    let id: NodeId = crate::engine::graph::ids::next_node_id();
    for sub_node in [SubNode::part_at(2), SubNode::STATE, SubNode::part_at(0)] {
        subscribers.insert(id, sub_node, Arc::downgrade(&strong));
    }
    let every: Readers = subscribers.reading(&SubNodesChanged::Every);
    let reached: Vec<SubNode> = every.iter().map(|(_, sub_node): &(NodeRef, SubNode)| *sub_node).collect();
    assert_eq!(reached, vec![SubNode::STATE, SubNode::part_at(0), SubNode::part_at(2)], "in sub-node order");
    assert_eq!(subscribers.live().len(), 1, "one child");
    assert!(subscribers.remove(id) && subscribers.is_empty(), "removed with every edge");
}

#[test]
fn subscribers_stay_in_id_order() {
    let mut subscribers: Subscribers = Subscribers::new();
    let (a, b, c): (NodeId, NodeId, NodeId) = (
        crate::engine::graph::ids::next_node_id(),
        crate::engine::graph::ids::next_node_id(),
        crate::engine::graph::ids::next_node_id(),
    );
    for id in [c, a, b] {
        subscribers.insert(id, SubNode::NODE, dangling());
    }
    assert_eq!(ids(&subscribers), vec![a, b, c]);
    assert!(subscribers.remove(b) && !subscribers.remove(b));
    assert!(subscribers.remove(a) && subscribers.remove(c) && subscribers.is_empty());
}

fn here() -> &'static str {
    "tests"
}

static HELD: crate::api::site::SupportHeldCounter = crate::api::site::SupportHeldCounter::new();
static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

/// A source node, which needs no runtime.
fn source() -> crate::api::handle::SourceHandle<u32> {
    use crate::api::options::{Options, Policies};
    use crate::expand::options::DefaultComparator;
    crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None)
}

#[test]
fn readers_of_a_change_are_gathered_into_a_list_sized_once() {
    use crate::api::handle::Readable;
    const MOST: usize = 64;
    let nodes: Vec<crate::api::handle::SourceHandle<u32>> = (0..MOST).map(|_: usize| source()).collect();
    let mut subscribers: Subscribers = Subscribers::new();
    for (at, node) in nodes.iter().enumerate() {
        let reads: SubNode = if at % 3 == 0 { SubNode::NODE } else { SubNode::STATE };
        subscribers.insert(
            crate::engine::graph::ids::next_node_id(),
            reads,
            Arc::downgrade(&node.__lithia_node().node),
        );
    }
    // A third read the value, 22 of 64: exactly that many, never a doubled guess of 32.
    let readers: Readers = subscribers.reading(&SubNodesChanged::one(SubNode::NODE));
    assert_eq!((readers.len(), readers.capacity()), (22, 22));
}

#[test]
fn live_children_are_gathered_into_a_list_sized_once() {
    use crate::api::handle::Readable;
    const MOST: usize = 64;
    let nodes: Vec<crate::api::handle::SourceHandle<u32>> = (0..MOST).map(|_: usize| source()).collect();
    for count in [1, 2, 3, MOST / 2, MOST] {
        let mut subscribers: Subscribers = Subscribers::new();
        for node in &nodes[..count] {
            let strong: NodeRef = node.__lithia_node().node;
            subscribers.insert(crate::engine::graph::ids::next_node_id(), SubNode::NODE, Arc::downgrade(&strong));
        }
        let live: Children = subscribers.live();
        assert_eq!(live.len(), count);
        // Inline up to two; past that, exactly the count, never a doubled guess.
        assert_eq!(live.capacity(), count.max(2), "{count} children");
    }
    // Removed subscribers still listed are not counted: 8 linked, 3 removed, 5 gathered into 5.
    let mut subscribers: Subscribers = Subscribers::new();
    let linked: Vec<NodeId> = (0..8).map(|_: usize| crate::engine::graph::ids::next_node_id()).collect();
    for (id, node) in linked.iter().zip(&nodes) {
        subscribers.insert(*id, SubNode::NODE, Arc::downgrade(&node.__lithia_node().node));
    }
    assert!(linked[..3].iter().all(|id: &NodeId| subscribers.remove(*id)));
    assert_eq!((subscribers.list.len(), subscribers.len()), (8, 5));
    let live: Children = subscribers.live();
    assert_eq!((live.len(), live.capacity()), (5, 5));
}

fn control() -> Arc<RunControl> {
    let node: WeakNodeRef = dangling();
    Arc::new(RunControl::new(node, None, Scope::new()))
}

fn slot(served: ServedList, restart: bool) -> RunSlot {
    RunSlot { restart, ..RunSlot::new(RunId::NONE, control(), served, false) }
}

/// An obligation to `window`, unreleased unless `released`.
fn owed(window: &Arc<PropagationWindow>, released: bool) -> ServedPropagationWindow {
    ServedPropagationWindow {
        window: window.clone(),
        writers: WriterSet::new(),
        tokens: 1,
        released,
        carry: Stamp::NONE,
        children_counted: false,
    }
}

fn list(records: Vec<ServedPropagationWindow>) -> ServedList {
    records.into_iter().collect()
}

/// An entry for a new propagation window of `scope`, due as `due`.
fn entry(scope: &Arc<Scope>, due: RunReason, framed: bool) -> (Arc<PropagationWindow>, OpenEntry) {
    let window: Arc<PropagationWindow> = PropagationWindow::root(scope);
    let mut entry: OpenEntry = OpenEntry::new(window.clone());
    entry.due = due;
    entry.children_counted = framed;
    (window, entry)
}

#[test]
fn an_entry_waits_to_be_decided_until_it_is_runnable_or_framed_or_waits_on_a_parent() {
    let scope: Arc<Scope> = Scope::new();
    for (due, framed, undecided) in [
        (RunReason::empty(), true, true),
        (RunReason::FIRST, true, true),
        (RunReason::FIRST | RunReason::REFLOW | RunReason::FORCE, true, true),
        (RunReason::RUNNABLE, true, false),
        (RunReason::FRAMING, true, false),
        (RunReason::RUNNABLE | RunReason::FRAMING, true, false),
    ] {
        let (_window, entry): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, due, framed);
        assert_eq!(entry.is_undecided(), undecided, "due {due:?}");
    }
    let (_window, mut waiting): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::empty(), true);
    waiting.owed_releases.add(0);
    assert!(!waiting.is_undecided(), "waiting on a parent");
}

#[test]
fn a_creator_decides_a_child_while_an_entry_is_undecided_or_a_run_is_coming() {
    let scope: Arc<Scope> = Scope::new();
    let child: crate::api::handle::SourceHandle<u32> = source();
    let sched = |setup: &dyn Fn(&mut SchedulingState)| -> Box<SchedulingState> {
        let mut sched: Box<SchedulingState> = new_sched();
        setup(&mut sched);
        sched
    };
    let put = |sched: &mut SchedulingState, due: RunReason| {
        let (window, entry): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, due, true);
        sched.body_run_state().entries.get_or_insert_with(window.id, || entry);
    };
    assert!(!sched(&|_: &mut SchedulingState| {}).decides(child.node.as_node()), "nothing in flight");
    assert!(
        sched(&|s: &mut SchedulingState| put(s, RunReason::FIRST)).decides(child.node.as_node()),
        "an entry not decided"
    );
    assert!(
        sched(&|s: &mut SchedulingState| put(s, RunReason::RUNNABLE)).decides(child.node.as_node()),
        "a run to start for a ready entry"
    );
    let mut running: Box<SchedulingState> = sched(&|s: &mut SchedulingState| put(s, RunReason::RUNNABLE));
    running.body_run_state().run_in_flight = Some(slot(ServedList::new(), false));
    assert!(!running.decides(child.node.as_node()), "a run in flight takes the ready entry");
    running.body_run_state().run_in_flight = Some(slot(ServedList::new(), true));
    assert!(running.decides(child.node.as_node()), "a run to restart");
    assert!(sched(&|s: &mut SchedulingState| s.queued = true).decides(child.node.as_node()), "a run spawned");
    let window: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    assert!(
        sched(&|s: &mut SchedulingState| s.body_run_state().handover.push(owed(&window, false)))
            .decides(child.node.as_node()),
        "a run to take over a handover"
    );
    let mut queued_behind_run: Box<SchedulingState> = sched(&|s: &mut SchedulingState| s.queued = true);
    queued_behind_run.body_run_state().run_in_flight = Some(slot(ServedList::new(), false));
    assert!(!queued_behind_run.decides(child.node.as_node()), "a queued run beside one in flight decides nothing new");
    child.node.as_node().lifetime().set_undecided(true);
    assert!(
        sched(&|_: &mut SchedulingState| {}).decides(child.node.as_node()),
        "the child is undecided by its keyed release"
    );
    child.node.as_node().lifetime().set_undecided(false);
}

#[test]
fn a_generation_released_takes_its_creation_edges_back_and_tells_a_trial() {
    let member: crate::api::handle::SourceHandle<u32> = source();
    let m: NodeRef = member.node.erased();
    let before: (u32, u64, bool) = (
        m.lifetime().support_flags.load(Ordering::SeqCst),
        m.lifetime().support_edges.load(Ordering::SeqCst),
        m.lifetime().is_undecided(),
    );
    m.lifetime().support_flags.store(crate::engine::lifetime::support::flags::BY_CREATOR, Ordering::SeqCst);
    m.lifetime().support_edges.store(1, Ordering::SeqCst);
    let trial: Arc<crate::engine::lifetime::support::trial::Trial> =
        crate::engine::lifetime::support::trial::Trial::fresh();
    let mut sched: Box<SchedulingState> = new_sched();
    sched.claim = Some(trial.clone());
    let mut out: Vec<NodeRef> = Vec::new();
    // No generation, no keyed nodes: nothing to take, nobody told.
    let let_go: LetGo = sched.take_generation(&mut out);
    assert!(out.is_empty() && let_go.of(&out).is_empty() && !trial.is_dirty());
    sched.creations_mut().generation.push(m.clone());
    let let_go: LetGo = sched.take_generation(&mut out);
    assert_eq!(let_go.of(&out).len(), 1, "the unkeyed member is let go of");
    crate::engine::lifetime::support::edges::creations_lost(&out, let_go);
    assert!(sched.creations_mut().generation.is_empty());
    assert_eq!(m.lifetime().support_edges.load(Ordering::SeqCst), 0, "its creation edge is taken back");
    assert_eq!(
        m.lifetime().support_flags.load(Ordering::SeqCst),
        crate::engine::lifetime::support::flags::LOST_CREATOR
    );
    assert!(m.lifetime().is_undecided(), "undecided until the release lands");
    assert!(trial.is_dirty(), "a trial that claimed the creator is told it lost creations");
    m.lifetime().support_flags.store(before.0, Ordering::SeqCst);
    m.lifetime().support_edges.store(before.1, Ordering::SeqCst);
    m.lifetime().set_undecided(before.2);
}

#[test]
fn losing_creations_tells_the_trial_that_claimed_the_node_and_no_other() {
    let mut sched: Box<SchedulingState> = new_sched();
    sched.lose_edges();
    let trial: Arc<crate::engine::lifetime::support::trial::Trial> =
        crate::engine::lifetime::support::trial::Trial::fresh();
    sched.claim = Some(trial.clone());
    assert!(!trial.is_dirty());
    sched.lose_edges();
    assert!(trial.is_dirty());
}

#[test]
fn the_unreleased_record_for_an_propagation_window_is_a_runs_or_the_handovers() {
    let scope: Arc<Scope> = Scope::new();
    let (e1, e2, e3): (Arc<PropagationWindow>, Arc<PropagationWindow>, Arc<PropagationWindow>) =
        (PropagationWindow::root(&scope), PropagationWindow::root(&scope), PropagationWindow::root(&scope));
    let mut sched: Box<SchedulingState> = new_sched();
    sched.body_run_state().handover = list(vec![owed(&e1, false), owed(&e3, true)]);
    assert_eq!(
        sched.body_run_state().owed_mut(e1.id).map(|record: &mut ServedPropagationWindow| record.window.id),
        Some(e1.id),
        "the handover's"
    );
    assert!(sched.body_run_state().owed_mut(e2.id).is_none());
    assert!(sched.body_run_state().owed_mut(e3.id).is_none(), "a released one is owed no more");
    sched.body_run_state().handover = ServedList::new();
    sched.body_run_state().run_in_flight =
        Some(slot(list(vec![owed(&e1, true), owed(&e2, false), owed(&e3, false)]), false));
    assert!(sched.body_run_state().owed_mut(e1.id).is_none(), "released");
    assert_eq!(
        sched.body_run_state().owed_mut(e2.id).map(|record: &mut ServedPropagationWindow| record.window.id),
        Some(e2.id)
    );
    assert_eq!(
        sched.body_run_state().owed_mut(e3.id).map(|record: &mut ServedPropagationWindow| record.window.id),
        Some(e3.id)
    );
    // A run that owes nothing for the propagation window leaves it to the handover, which a run in flight does not
    // have; the record found is the one for that propagation window, not the first unreleased.
    let owes: Option<bool> = sched
        .body_run_state()
        .owed_mut(e2.id)
        .map(|record: &mut ServedPropagationWindow| std::mem::replace(&mut record.children_counted, true));
    assert_eq!(owes, Some(false));
    assert!(
        sched
            .body_run_state()
            .run_in_flight
            .as_ref()
            .is_some_and(|run: &RunSlot| run.served[1].children_counted && !run.served[2].children_counted)
    );
    assert!(sched.body_run_state().owes_a_release());
    sched.body_run_state().run_in_flight = Some(slot(list(vec![owed(&e1, true)]), false));
    assert!(sched.body_run_state().owes_a_release(), "its first poll has yet to release");
    sched.body_run_state().run_in_flight.as_ref().expect("the run").control.set_first_release_done();
    assert!(!sched.body_run_state().owes_a_release(), "a run owing nothing unreleased");
    sched.body_run_state().run_in_flight = None;
    assert!(!sched.body_run_state().owes_a_release());
    sched.body_run_state().handover = list(vec![owed(&e2, true), owed(&e3, false)]);
    assert!(sched.body_run_state().owes_a_release(), "the handover's, with no run");
    let released: RunSlot = slot(ServedList::new(), false);
    released.control.set_first_release_done();
    sched.body_run_state().run_in_flight = Some(released);
    assert!(!sched.body_run_state().owes_a_release(), "the run's list is the one that counts while it is in flight");
}

#[test]
fn the_readers_of_a_change_are_the_edges_to_a_sub_node_it_changed() {
    let nodes: Vec<crate::api::handle::SourceHandle<u32>> = (0..3).map(|_: usize| source()).collect();
    let mut sched: Box<SchedulingState> = new_sched();
    let (first, second): (SubNode, SubNode) = (SubNode::part_at(0), SubNode::part_at(1));
    let reads: [&[SubNode]; 3] = [&[first], &[second], &[first, second]];
    let ids: Vec<NodeId> =
        nodes.iter().map(|node: &crate::api::handle::SourceHandle<u32>| node.node.as_node().identity().id).collect();
    for ((node, id), reads) in nodes.iter().zip(&ids).zip(reads) {
        for sub_node in reads {
            sched.subscribers.insert(*id, *sub_node, Arc::downgrade(&node.node.erased()));
        }
    }
    let of = |readers: Readers| -> Vec<NodeId> {
        readers.iter().map(|(child, _): &(NodeRef, SubNode)| child.identity().id).collect()
    };
    assert_eq!(of(sched.readers(&SubNodesChanged::Every)), vec![ids[0], ids[1], ids[2], ids[2]]);
    assert_eq!(of(sched.readers(&SubNodesChanged::one(first))), vec![ids[0], ids[2]]);
    assert_eq!(of(sched.readers(&SubNodesChanged::one(second))), vec![ids[1], ids[2]]);
    let children: Children = sched.children();
    assert_eq!(children.iter().map(|child: &NodeRef| child.identity().id).collect::<Vec<NodeId>>(), ids);
}

#[test]
fn a_node_is_busy_while_a_run_is_in_flight_queued_handed_over_or_releasing() {
    let scope: Arc<Scope> = Scope::new();
    let window: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    let (ep, entry): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::empty(), true);
    type Setup = fn(&mut SchedulingState, &Arc<PropagationWindow>);
    let cases: [(&str, Setup, bool, bool); 9] = [
        ("idle", |_: &mut SchedulingState, _: &Arc<PropagationWindow>| {}, false, false),
        (
            "run",
            |s: &mut SchedulingState, _: &Arc<PropagationWindow>| {
                s.body_run_state().run_in_flight = Some(slot(ServedList::new(), false))
            },
            true,
            true,
        ),
        ("queued", |s: &mut SchedulingState, _: &Arc<PropagationWindow>| s.queued = true, true, true),
        (
            "handover",
            |s: &mut SchedulingState, e: &Arc<PropagationWindow>| s.body_run_state().handover.push(owed(e, false)),
            true,
            true,
        ),
        ("releasing", |s: &mut SchedulingState, _: &Arc<PropagationWindow>| s.releasing = true, true, true),
        ("unseeded", |s: &mut SchedulingState, _: &Arc<PropagationWindow>| s.creation_undelivered = true, false, true),
        ("cut", |s: &mut SchedulingState, _: &Arc<PropagationWindow>| s.cut_reruns_owed.note_cut(), false, true),
        ("closed", |s: &mut SchedulingState, _: &Arc<PropagationWindow>| s.disposed = true, false, false),
        (
            "both",
            |s: &mut SchedulingState, _: &Arc<PropagationWindow>| {
                s.queued = true;
                s.releasing = true
            },
            true,
            true,
        ),
    ];
    for (name, setup, busy, not_quiet) in cases {
        let mut sched: Box<SchedulingState> = new_sched();
        setup(&mut sched, &window);
        assert_eq!((sched.busy(), !sched.is_quiet()), (busy, not_quiet), "{name}");
    }
    let mut sched: Box<SchedulingState> = new_sched();
    assert!(sched.is_quiet());
    sched.body_run_state().entries.get_or_insert_with(ep.id, || entry);
    assert!(!sched.busy() && !sched.is_quiet(), "an open entry is no run work, but not quiet");
}

#[test]
fn a_node_is_at_work_while_a_run_is_under_way_queued_or_owed_or_it_awaits_a_load() {
    let scope: Arc<Scope> = Scope::new();
    let window: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    let node: NodeRef = source().node.erased();
    let at_work = |setup: &dyn Fn(&mut SchedulingState)| -> bool {
        let mut sched: Box<SchedulingState> = new_sched();
        setup(&mut sched);
        sched.is_at_work(node.as_node())
    };
    assert!(!at_work(&|_: &mut SchedulingState| {}));
    assert!(!at_work(&|s: &mut SchedulingState| s.releasing = true), "it only lets go of what a run created");
    assert!(!SchedulingState::new(false).is_at_work(node.as_node()), "one without a body has no run");
    assert!(
        at_work(&|s: &mut SchedulingState| s.body_run_state().run_in_flight = Some(slot(ServedList::new(), false)))
    );
    assert!(at_work(&|s: &mut SchedulingState| s.body_run_state().handover.push(owed(&window, false))));
    assert!(at_work(&|s: &mut SchedulingState| {
        s.body_run_state().entries.get_or_insert_with(window.id, || OpenEntry::new(window.clone()));
    }));
    assert!(at_work(&|s: &mut SchedulingState| s.body_run_state().owes_a_run = true));
    assert!(at_work(&|s: &mut SchedulingState| s.queued = true));
    assert!(at_work(&|s: &mut SchedulingState| s.creation_undelivered = true));
    let idle = |_: &mut SchedulingState| {};
    node.lifetime().loads_landing.fetch_add(1, Ordering::SeqCst);
    assert!(at_work(&idle), "a load lands");
    node.lifetime().loads_landing.fetch_sub(1, Ordering::SeqCst);
    node.visible_state().await_load(Load::new(None), LoadOwner::Outside).wake();
    assert!(at_work(&idle), "it awaits a load");
    node.visible_state().drop_every_load().wake();
    assert!(!at_work(&idle));
}

#[test]
fn opening_an_entry_frames_it_and_decides_an_upgraded_one_again() {
    let scope: Arc<Scope> = Scope::new();
    let mut sched: Box<SchedulingState> = new_sched();
    // An entry an uncounted release opened and a run decided: framing it takes its ready mark back.
    let (unframed, entry_unframed): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::RUNNABLE, false);
    sched.body_run_state().entries.get_or_insert_with(unframed.id, || entry_unframed);
    let (opened_entry, children): (&mut OpenEntry, Option<Readers>) = sched.open_entry(&unframed);
    assert!(opened_entry.children_counted && !opened_entry.due.contains(RunReason::RUNNABLE));
    assert!(children.is_some(), "its children were not counted");
    // An entry already framed keeps what it was decided.
    let (framed, entry_framed): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::RUNNABLE, true);
    sched.body_run_state().entries.get_or_insert_with(framed.id, || entry_framed);
    let (kept, children): (&mut OpenEntry, Option<Readers>) = sched.open_entry(&framed);
    assert!(kept.children_counted && kept.due.contains(RunReason::RUNNABLE));
    assert!(children.is_none());
    // A new entry is opened framed, counted for its children, with no ready mark.
    let fresh: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    let (opened, children): (&mut OpenEntry, Option<Readers>) = sched.open_entry(&fresh);
    assert!(opened.children_counted && !opened.due.contains(RunReason::RUNNABLE));
    assert!(children.is_some());
    // A run owing the propagation window that counted its children leaves none to count.
    let counted: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    let mut record: ServedPropagationWindow = owed(&counted, false);
    record.children_counted = true;
    sched.body_run_state().run_in_flight = Some(slot(list(vec![record]), false));
    let (_, children): (&mut OpenEntry, Option<Readers>) = sched.open_entry(&counted);
    assert!(children.is_none());
}

#[test]
fn entries_are_found_changed_and_removed_by_their_propagation_window() {
    let scope: Arc<Scope> = Scope::new();
    let mut entries: OpenEntriesByPropagationWindow = OpenEntriesByPropagationWindow::default();
    let (a, entry_a): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::FIRST, true);
    let (b, entry_b): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::REFLOW, true);
    let c: Arc<PropagationWindow> = PropagationWindow::root(&scope);
    entries.get_or_insert_with(b.id, || entry_b);
    entries.get_or_insert_with(a.id, || entry_a);
    assert!(entries.contains_key(&a.id) && entries.contains_key(&b.id) && !entries.contains_key(&c.id));
    assert!(entries.get(&a.id).is_some_and(|found: &OpenEntry| found.due == RunReason::FIRST));
    assert!(entries.get(&c.id).is_none());
    entries.get_mut(&b.id).expect("an entry").due = RunReason::FORCE;
    assert!(entries.get(&b.id).is_some_and(|found: &OpenEntry| found.due == RunReason::FORCE));
    assert!(entries.get_mut(&c.id).is_none());
    assert_eq!(
        entries.keys().copied().collect::<Vec<PropagationWindowId>>(),
        vec![a.id, b.id],
        "in propagation window order"
    );
    assert!(entries.remove(&a.id).is_some() && entries.remove(&a.id).is_none());
    assert!(!entries.contains_key(&a.id) && !entries.is_empty());
}

#[test]
fn an_entry_is_ready_when_runnable_and_waiting_on_no_parent() {
    let scope: Arc<Scope> = Scope::new();
    for (due, waits, ready) in [
        (RunReason::RUNNABLE, false, true),
        (RunReason::RUNNABLE, true, false),
        (RunReason::FIRST, false, false),
        (RunReason::empty(), true, false),
    ] {
        let (_, mut entry): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, due, true);
        if waits {
            entry.owed_releases.add(0);
        }
        assert_eq!(entry.is_ready(), ready, "{due:?}, waiting {waits}");
    }
}

#[test]
fn an_entry_due_only_for_a_reflow_has_no_newer_change() {
    let scope: Arc<Scope> = Scope::new();
    let (older, newer): (Stamp, Stamp) =
        (crate::engine::graph::ids::next_stamp(), crate::engine::graph::ids::next_stamp());
    assert!(older < newer);
    let cases: [(RunReason, Stamp, Stamp, bool); 10] = [
        (RunReason::REFLOW, older, older, true),
        (RunReason::REFLOW, older, newer, true),
        (RunReason::REFLOW, newer, older, false),
        (RunReason::REFLOW | RunReason::RUNNABLE | RunReason::CUT, older, newer, true),
        (RunReason::REFLOW | RunReason::FIRST, older, newer, false),
        (RunReason::REFLOW | RunReason::FORCE, older, newer, false),
        (RunReason::FIRST | RunReason::FORCE, older, newer, false),
        (RunReason::REFLOW | RunReason::CUT_RERUN, older, newer, false),
        (RunReason::RUNNABLE, older, newer, false),
        (RunReason::empty(), older, newer, false),
    ];
    // Whether a change at `newest` is newer than what the run that started at `ran_at` saw.
    for (due, newest, ran_at, only) in cases {
        let (_, mut entry): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, due, true);
        entry.newest = newest;
        assert_eq!(entry.reflow_only(ran_at), only, "{due:?} newest {newest:?} ran {ran_at:?}");
    }
}

#[test]
fn input_that_waits_in_one_scope_folds_into_one_record() {
    use crate::engine::graph::ids::{WriterId, next_stamp};
    use crate::engine::graph::scheduling::run_slot::WaitingInput;
    let (scope, other): (Arc<Scope>, Arc<Scope>) = (Scope::new(), Scope::new());
    let (older, newer): (Arc<PropagationWindow>, Arc<PropagationWindow>) =
        (PropagationWindow::root(&scope), PropagationWindow::root(&scope));
    let apart: Arc<PropagationWindow> = PropagationWindow::root(&other);
    let (first, second): (Stamp, Stamp) = (next_stamp(), next_stamp());
    let input = |window: &Arc<PropagationWindow>, writer: u64, newest: Stamp, due: RunReason| -> WaitingInput {
        let writers: WriterSet = WriterSet::new().with(Some(WriterId::lineage(writer)));
        WaitingInput { window: window.clone(), writers, newest, due }
    };
    // Whichever settles last, the newest window and change stay.
    for newer_first in [false, true] {
        let mut slot: RunSlot = slot(ServedList::new(), false);
        let mut inputs: [WaitingInput; 2] =
            [input(&older, 1, first, RunReason::REFLOW), input(&newer, 2, second, RunReason::empty())];
        if newer_first {
            inputs.reverse();
        }
        inputs.into_iter().for_each(|input: WaitingInput| slot.keep_waiting_input(input));
        slot.keep_waiting_input(input(&apart, 3, first, RunReason::REFLOW));
        let [folded, alone]: &[WaitingInput; 2] = slot.waiting_input.as_slice().try_into().expect("one for each scope");
        assert!(Arc::ptr_eq(&folded.window, &newer) && Arc::ptr_eq(&alone.window, &apart));
        let kept = |id: u64| -> bool { folded.writers.contains(WriterId::lineage(id)) };
        assert!(kept(1) && kept(2) && !kept(3));
        assert_eq!((folded.newest, folded.due), (second, RunReason::REFLOW));
        // It waits for the run's end only where a run has read its change.
        assert!(folded.is_reflow_only(second) && !folded.is_reflow_only(first));
    }
}

#[test]
fn records_for_one_propagation_window_merge_into_one() {
    let scope: Arc<Scope> = Scope::new();
    let (e1, e2): (Arc<PropagationWindow>, Arc<PropagationWindow>) =
        (PropagationWindow::root(&scope), PropagationWindow::root(&scope));
    let (low, high): (Stamp, Stamp) =
        (crate::engine::graph::ids::next_stamp(), crate::engine::graph::ids::next_stamp());
    let writer = |n: u64| -> WriterSet {
        let mut set: WriterSet = WriterSet::new();
        set.insert(crate::engine::graph::ids::WriterId::lineage(n));
        set
    };
    let record = |window: &Arc<PropagationWindow>,
                  tokens: u32,
                  released: bool,
                  carry: Stamp,
                  children_counted: bool,
                  n: u64|
     -> ServedPropagationWindow {
        ServedPropagationWindow {
            window: window.clone(),
            writers: writer(n),
            tokens,
            released,
            carry,
            children_counted,
        }
    };
    let mut served: ServedList = ServedList::new();
    merge_served(&mut served, record(&e1, 1, true, low, false, 1));
    merge_served(&mut served, record(&e2, 5, false, low, true, 2));
    assert_eq!(served.len(), 2, "one record per propagation window");
    merge_served(&mut served, record(&e1, 2, true, high, true, 3));
    assert_eq!(served.len(), 2);
    let merged: &ServedPropagationWindow = &served[0];
    assert_eq!((merged.tokens, merged.released, merged.carry, merged.children_counted), (3, true, high, true));
    assert!(merged.writers.contains(crate::engine::graph::ids::WriterId::lineage(1)));
    assert!(merged.writers.contains(crate::engine::graph::ids::WriterId::lineage(3)));
    assert!(
        !merged.writers.contains(crate::engine::graph::ids::WriterId::lineage(2)),
        "another propagation window's writers"
    );
    // Released only if both were; framed if either was.
    merge_served(&mut served, record(&e1, 1, false, Stamp::NONE, false, 4));
    let merged: &ServedPropagationWindow = &served[0];
    assert_eq!((merged.tokens, merged.released, merged.carry, merged.children_counted), (4, false, high, true));
    assert_eq!((served[1].tokens, served[1].released, served[1].children_counted), (5, false, true));
    merge_served(&mut served, record(&e2, 1, true, low, false, 5));
    assert_eq!((served[1].tokens, served[1].released, served[1].children_counted), (6, false, true));
}

#[test]
fn a_subscriber_linked_again_replaces_its_entry_and_takes_back_its_mark() {
    let mut subscribers: Subscribers = Subscribers::new();
    let [a, b, c]: [NodeId; 3] = std::array::from_fn(|_: usize| crate::engine::graph::ids::next_node_id());
    for id in [a, b, c] {
        subscribers.insert(id, SubNode::NODE, dangling());
    }
    // The last edge again is the same, not a second one.
    subscribers.insert(c, SubNode::NODE, dangling());
    assert_eq!((ids(&subscribers), subscribers.len()), (vec![a, b, c], 3));
    // One marked removed, linked again: no longer removed.
    assert!(subscribers.remove(a));
    assert_eq!((subscribers.list.len(), subscribers.len()), (3, 2));
    subscribers.insert(a, SubNode::NODE, dangling());
    assert_eq!((subscribers.list.len(), subscribers.len(), subscribers.removed), (3, 3, 0));
    // An id that sorts between two is placed there.
    let mut sparse: Subscribers = Subscribers::new();
    sparse.insert(a, SubNode::NODE, dangling());
    sparse.insert(c, SubNode::NODE, dangling());
    sparse.insert(b, SubNode::NODE, dangling());
    assert_eq!(ids(&sparse), vec![a, b, c]);
}

#[test]
fn entries_know_whether_they_are_empty_and_list_what_they_hold() {
    let scope: Arc<Scope> = Scope::new();
    let mut entries: OpenEntriesByPropagationWindow = OpenEntriesByPropagationWindow::default();
    assert!(entries.is_empty() && entries.iter().next().is_none() && entries.keys().next().is_none());
    let made: Vec<(Arc<PropagationWindow>, OpenEntry)> =
        (0..3).map(|_: usize| entry(&scope, RunReason::FIRST, true)).collect();
    let windows: Vec<PropagationWindowId> =
        made.iter().map(|(window, _): &(Arc<PropagationWindow>, OpenEntry)| window.id).collect();
    for (window, entry) in made {
        entries.get_or_insert_with(window.id, || entry);
    }
    assert!(!entries.is_empty());
    assert_eq!(
        entries.iter().map(|(id, _): (&PropagationWindowId, &OpenEntry)| *id).collect::<Vec<PropagationWindowId>>(),
        windows
    );
    assert_eq!(entries.keys().copied().collect::<Vec<PropagationWindowId>>(), windows);
    assert_eq!(entries.values().count(), 3);
    // Taking removes what is accepted, in propagation window order, and leaves the rest.
    let mut taken: Vec<PropagationWindowId> = Vec::new();
    entries
        .take_where(|entry: &OpenEntry| entry.window.id != windows[1], |entry: OpenEntry| taken.push(entry.window.id));
    assert_eq!(taken, vec![windows[0], windows[2]]);
    assert_eq!(entries.keys().copied().collect::<Vec<PropagationWindowId>>(), vec![windows[1]]);
    assert!(entries.remove(&windows[1]).is_some());
    assert!(entries.is_empty());
}

#[test]
fn a_run_is_to_start_while_none_is_in_flight_and_an_entry_is_ready() {
    let scope: Arc<Scope> = Scope::new();
    let mut sched: Box<SchedulingState> = new_sched();
    assert!(!sched.body_run_state().has_a_run_to_start(), "no entry");
    let (waiting, mut entry_waiting): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::RUNNABLE, true);
    entry_waiting.owed_releases.add(0);
    sched.body_run_state().entries.get_or_insert_with(waiting.id, || entry_waiting);
    assert!(!sched.body_run_state().has_a_run_to_start(), "an entry waiting on a parent");
    let (ready, entry_ready): (Arc<PropagationWindow>, OpenEntry) = entry(&scope, RunReason::RUNNABLE, true);
    sched.body_run_state().entries.get_or_insert_with(ready.id, || entry_ready);
    assert!(sched.body_run_state().has_a_run_to_start());
    sched.body_run_state().run_in_flight = Some(slot(ServedList::new(), false));
    assert!(!sched.body_run_state().has_a_run_to_start(), "the run in flight takes it");
}
