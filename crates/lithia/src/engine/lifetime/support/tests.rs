// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::SourceHandle;
use crate::api::options::{Options, Policies};
use crate::api::site::SupportHeldCounter;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::OutputLifetime;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::RISING;
use crate::engine::lifetime::support::counts::{
    apply, count, crossing_up_pending, derive_support_flags, flags_lag_counts, flags_of, is_held, settle_now, unread,
};
use crate::engine::lifetime::support::edges::{
    add_writer, count_creation_edge, count_parent_edge, creation_lost, settle_output, writer_freed,
};
use crate::engine::lifetime::support::flags::{BLOCKS, BY_CREATOR, INFLIGHT, SUPPORTED};
use crate::engine::lifetime::support::marks::{lift, lift_marks};
use crate::engine::lifetime::support::rise::{SEEN_INLINE, Seen, add_anchors, out_edges, rise_walk};
use crate::expand::hosts::source_host;
use crate::expand::options::DefaultComparator;
use crate::expand::outputs::{OutputDecl, OutputIndex, output_decl};

fn here() -> &'static str {
    "tests"
}

static HELD: SupportHeldCounter = SupportHeldCounter::new();
static SITE: crate::Site =
    crate::Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

/// A source node, which needs no runtime, anchored by its handle.
fn source() -> SourceHandle<u32> {
    crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None)
}

/// A node's counts and marks as creation left them, to put back before its handle drops.
struct Counts {
    flags: u32,
    edges: i64,
    blocked: i64,
    anchors: usize,
}

impl Counts {
    fn of(node: &dyn AnyNode) -> Counts {
        Counts {
            flags: flags_of(node.lifetime()),
            edges: count(&node.lifetime().support_edges),
            blocked: count(&node.lifetime().blocking_parents),
            anchors: node.lifetime().anchors.load(Ordering::SeqCst),
        }
    }

    fn restore(&self, node: &dyn AnyNode) {
        node.lifetime().support_flags.store(self.flags, Ordering::SeqCst);
        node.lifetime().support_edges.store(self.edges as u64, Ordering::SeqCst);
        node.lifetime().blocking_parents.store(self.blocked as u64, Ordering::SeqCst);
        node.lifetime().anchors.store(self.anchors, Ordering::SeqCst);
    }
}

/// Puts `node`'s counts to `flags` and no edges.
fn reset(node: &dyn AnyNode, flags: u32) {
    node.lifetime().support_flags.store(flags, Ordering::SeqCst);
    node.lifetime().support_edges.store(0, Ordering::SeqCst);
    node.lifetime().blocking_parents.store(0, Ordering::SeqCst);
}

#[test]
fn a_new_edge_counts_what_its_parent_is() {
    let (parent, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (parent.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    // What the parent is, and the edges and blocks the child counts.
    let cases: [(u32, i64, i64); 5] =
        [(0, 0, 0), (SUPPORTED, 1, 0), (BLOCKS, 0, 1), (SUPPORTED | BLOCKS | INFLIGHT, 1, 1), (INFLIGHT, 0, 0)];
    for (parent_flags, edges, blocked) in cases {
        reset(p.as_node(), parent_flags);
        reset(c.as_node(), 0);
        count_parent_edge(c.lifetime(), p.as_node(), None);
        let counted: (i64, i64, u32) =
            (count(&c.lifetime().support_edges), count(&c.lifetime().blocking_parents), flags_of(c.lifetime()));
        assert_eq!(counted, (edges, blocked, 0), "a parent flagged {parent_flags}");
    }
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}

#[test]
fn a_new_member_counts_what_its_creator_is() {
    let (creator, member): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (k, m): (NodeRef, NodeRef) = (creator.node.erased(), member.node.erased());
    let (before_k, before_m): (Counts, Counts) = (Counts::of(k.as_node()), Counts::of(m.as_node()));
    // What the creator is, the edges the member counts, and the flags it ends with.
    let cases: [(u32, i64, u32); 4] =
        [(0, 0, 0), (SUPPORTED, 1, BY_CREATOR), (SUPPORTED | INFLIGHT, 1, BY_CREATOR), (BLOCKS, 0, 0)];
    for (creator_flags, edges, flags) in cases {
        reset(k.as_node(), creator_flags);
        reset(m.as_node(), 0);
        count_creation_edge(m.lifetime(), k.lifetime());
        let counted: (i64, u32) = (count(&m.lifetime().support_edges), flags_of(m.lifetime()));
        assert_eq!(counted, (edges, flags), "a creator flagged {creator_flags}");
    }
    before_k.restore(k.as_node());
    before_m.restore(m.as_node());
}

#[test]
fn a_node_its_creator_let_go_of_takes_back_the_edge_that_was_counted_once() {
    let member: SourceHandle<u32> = source();
    let m: NodeRef = member.node.erased();
    let before: Counts = Counts::of(m.as_node());
    reset(m.as_node(), SUPPORTED | BY_CREATOR);
    m.lifetime().support_edges.store(2, Ordering::SeqCst);
    // The first takes back the creator's edge; with none counted, nothing is taken back.
    for counted in [true, false] {
        assert_eq!(creation_lost(m.lifetime()), counted);
        assert_eq!((count(&m.lifetime().support_edges), flags_of(m.lifetime())), (1, SUPPORTED));
    }
    before.restore(m.as_node());
}

#[test]
fn a_new_writer_counts_an_edge_on_its_targets_only_while_it_is_supported() {
    let (writer, target): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (w, t): (NodeRef, NodeRef) = (writer.node.erased(), target.node.erased());
    let (before_w, before_t): (Counts, Counts) = (Counts::of(w.as_node()), Counts::of(t.as_node()));
    for (writer_flags, edges) in [(0, 0), (SUPPORTED, 1), (SUPPORTED | BLOCKS, 1), (BLOCKS, 0)] {
        reset(w.as_node(), writer_flags);
        reset(t.as_node(), 0);
        add_writer(&w, std::slice::from_ref(&t));
        assert_eq!(count(&t.lifetime().support_edges), edges, "a writer marked {writer_flags}");
        assert!(w.scheduling().lock().registered);
        *t.lifetime().writing_nodes.lock() = None;
    }
    before_w.restore(w.as_node());
    before_t.restore(t.as_node());
}

#[test]
fn a_freed_writer_takes_back_its_edges_only_if_it_registered_supported() {
    let target: SourceHandle<u32> = source();
    let t: NodeRef = target.node.erased();
    let writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let w: NodeRef = writer.node.erased();
    let (before_w, before_t): (Counts, Counts) = (Counts::of(w.as_node()), Counts::of(t.as_node()));
    let _op: Operation = crate::engine::lifetime::op::enter();
    assert_eq!(count(&t.lifetime().support_edges), 1, "creation counted the edge");
    // Whether it registered, the flags it was freed with, and the edges its target is left with.
    for (registered, writer_flags, edges) in
        [(true, SUPPORTED, 0), (true, SUPPORTED | BLOCKS, 0), (false, SUPPORTED, 1), (true, 0, 1)]
    {
        reset(w.as_node(), writer_flags);
        t.lifetime().support_edges.store(1, Ordering::SeqCst);
        writer_freed(w.as_node(), registered);
        assert_eq!(count(&t.lifetime().support_edges), edges, "{registered} {writer_flags}");
        t.lifetime().support_flags.store(before_t.flags, Ordering::SeqCst);
    }
    before_w.restore(w.as_node());
    before_t.restore(t.as_node());
}

#[test]
fn support_holds_a_node_while_it_keeps_a_reference_to_it() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    assert!(!is_held(n.lifetime()));
    *n.lifetime().support.lock() = Some(n.clone());
    assert!(is_held(n.lifetime()));
    n.lifetime().support.lock().take();
    assert!(!is_held(n.lifetime()));
}

/// A memo as `unread` finds it: held by support, with no anchor, capture, target or reader.
fn memo(node: &NodeRef) -> Counts {
    let before: Counts = Counts::of(node.as_node());
    node.lifetime().anchors.store(0, Ordering::SeqCst);
    *node.lifetime().support.lock() = Some(node.clone());
    before
}

fn unmemo(node: &NodeRef, before: &Counts) {
    node.lifetime().support.lock().take();
    node.lifetime().captured.store(0, Ordering::SeqCst);
    before.restore(node.as_node());
}

#[test]
fn a_memo_nothing_reads_is_found_only_if_support_alone_keeps_it() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = memo(&n);
    assert_eq!(unread(&*n).map(|site: &crate::Site| site.line), Some(SITE.line), "kept by support alone");
    // An anchor or a rise under way that is not one, a capture, or a hold it lacks.
    n.lifetime().anchors.store(RISING, Ordering::SeqCst);
    assert!(unread(&*n).is_some(), "a rise not done anchors nothing yet");
    n.lifetime().anchors.store(1, Ordering::SeqCst);
    assert!(unread(&*n).is_none(), "an anchor");
    n.lifetime().anchors.store(0, Ordering::SeqCst);
    n.lifetime().captured.store(1, Ordering::SeqCst);
    assert!(unread(&*n).is_none(), "a capture");
    n.lifetime().captured.store(0, Ordering::SeqCst);
    n.lifetime().support.lock().take();
    assert!(unread(&*n).is_none(), "not held");
    unmemo(&n, &before);

    let unit: SourceHandle<()> =
        crate::expand::create::source(&SITE, (), Options::new(Policies::new()), |_: DefaultComparator<()>| None);
    let u: NodeRef = unit.node.erased();
    let before_unit: Counts = memo(&u);
    assert!(unread(&*u).is_none(), "an effect has no value to read");
    unmemo(&u, &before_unit);

    let target: SourceHandle<u32> = source();
    let t: NodeRef = target.node.erased();
    let writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let w: NodeRef = writer.node.erased();
    let before_writer: Counts = memo(&w);
    assert!(unread(&*w).is_none(), "a writer is read through its targets");
    unmemo(&w, &before_writer);
}

/// A node that writes `to`.
fn writes_into(to: &NodeRef) -> (SourceHandle<u32>, NodeRef) {
    let writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(to),
        crate::api::options::Policies::new(),
    );
    let node: NodeRef = writer.node.erased();
    (writer, node)
}

/// A node with `anchors` anchors, `edges` and `blocked` counts, scoped or not, and no flags.
fn counted(node: &dyn AnyNode, anchors: usize, edges: i64, blocked: i64, scoped: bool, flags: u32) {
    node.lifetime().anchors.store(anchors, Ordering::SeqCst);
    node.lifetime().support_edges.store(edges as u64, Ordering::SeqCst);
    node.lifetime().blocking_parents.store(blocked as u64, Ordering::SeqCst);
    node.lifetime().scoped.store(scoped, Ordering::SeqCst);
    node.lifetime().support_flags.store(flags, Ordering::SeqCst);
}

#[test]
fn support_reaches_a_node_an_anchor_or_an_unblocked_edge_holds_and_blocks_what_is_scoped_or_blocked() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    let scoped_before: bool = n.lifetime().scoped.load(Ordering::SeqCst);
    // Anchors, edges, blocked, scoped, and what support makes of them: (live, blocks).
    type Case = (usize, i64, i64, bool, (bool, bool));
    let cases: [Case; 9] = [
        (0, 0, 0, false, (false, false)),
        (1, 0, 0, false, (true, false)),
        (2, 3, 0, true, (true, false)),
        (0, 1, 0, false, (true, false)),
        (0, 1, 0, true, (false, true)),
        (0, 1, 1, false, (false, true)),
        (0, 0, 1, false, (false, true)),
        (RISING, 1, 0, false, (true, false)),
        (RISING | 1, 0, 0, true, (true, false)),
    ];
    for (anchors, edges, blocked, scoped, expected) in cases {
        counted(n.as_node(), anchors, edges, blocked, scoped, 0);
        assert_eq!(
            derive_support_flags(n.as_node()),
            expected,
            "{anchors} anchors, {edges} edges, {blocked} blocked, scoped {scoped}"
        );
    }
    // Whether the flags lag the counts.
    counted(n.as_node(), 0, 0, 0, false, 0);
    assert!(!flags_lag_counts(n.as_node()));
    counted(n.as_node(), 0, 0, 0, false, SUPPORTED);
    assert!(flags_lag_counts(n.as_node()), "flagged live, counts say not");
    counted(n.as_node(), 0, 1, 0, false, 0);
    assert!(flags_lag_counts(n.as_node()), "counts say live, not flagged");
    counted(n.as_node(), 0, 1, 0, false, SUPPORTED);
    assert!(!flags_lag_counts(n.as_node()));
    counted(n.as_node(), 0, 1, 0, true, 0);
    assert!(flags_lag_counts(n.as_node()), "counts say blocks, not flagged");
    counted(n.as_node(), 0, 1, 0, true, BLOCKS);
    assert!(!flags_lag_counts(n.as_node()));
    counted(n.as_node(), 0, 0, 0, false, BLOCKS);
    assert!(flags_lag_counts(n.as_node()), "flagged blocks, counts say not");
    counted(n.as_node(), 0, 0, 0, false, INFLIGHT | BY_CREATOR);
    assert!(!flags_lag_counts(n.as_node()), "other flags are no lag");
    before.restore(n.as_node());
    n.lifetime().scoped.store(scoped_before, Ordering::SeqCst);
}

/// Makes `node` a ghost, its outputs apart.
fn become_ghost(node: &NodeRef) {
    node.visible_state().transition(
        crate::engine::graph::visible_state::phase::GHOST,
        crate::engine::graph::visible_state::phase::PENDING,
    );
}

#[test]
fn a_ghost_is_reached_by_no_support_but_that_of_its_writers() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    counted(n.as_node(), 1, 1, 0, false, 0);
    assert!(derive_support_flags(n.as_node()).0);
    become_ghost(&n);
    assert!(!derive_support_flags(n.as_node()).0);
    // Scoped, blocked and with no other edge: a node that may write it counts all the same.
    counted(n.as_node(), 1, 0, 1, true, 0);
    n.lifetime().writing_nodes.lock().get_or_insert_with(Box::default).supporting = 1;
    assert_eq!(derive_support_flags(n.as_node()), (true, false));
    *n.lifetime().writing_nodes.lock() = None;
    assert_eq!(derive_support_flags(n.as_node()), (false, false));
    n.lifetime().scoped.store(false, Ordering::SeqCst);
}

/// A source node that hosts one output, held by its handle alone.
fn host_of_one_output() -> SourceHandle<()> {
    let own: Options<u32> = Options::new(Policies::new());
    let output: OutputDecl = output_decl(&SITE, OutputIndex::new(0), Some(0), own, |_: DefaultComparator<u32>| None);
    source_host(&SITE, (), Options::new(Policies::new()), vec![output])
}

/// A node that reads the output of `host`, or `host`'s own value, and what it counts of its parents alone.
fn reader_of_part(host: &NodeRef, output_index: Option<u32>) -> SourceHandle<u32> {
    let reader: SourceHandle<u32> = source();
    let r: NodeRef = reader.node.erased();
    let part: SubNode = SubNode::value_of(output_index);
    let mut sched: SchedulingLockGuard<'_> = host.scheduling().lock();
    sched.subscribers.insert(r.identity().id, part, Arc::downgrade(&r));
    count_parent_edge(r.lifetime(), host.as_node(), output_index);
    drop(sched);
    reader
}

#[test]
fn a_ghosts_living_output_supports_its_readers_while_it_is_held_itself() {
    let _op: Operation = crate::engine::lifetime::op::enter();
    let host: SourceHandle<()> = host_of_one_output();
    let h: NodeRef = host.node.erased();
    let own: &OutputLifetime = h.outputs()[0].lifetime();
    let (of_output, of_host): (SourceHandle<u32>, SourceHandle<u32>) =
        (reader_of_part(&h, Some(0)), reader_of_part(&h, None));
    let edges = |reader: &SourceHandle<u32>| -> i64 { count(&reader.node.erased().lifetime().support_edges) };
    let blocked = |reader: &SourceHandle<u32>| -> i64 { count(&reader.node.erased().lifetime().blocking_parents) };
    assert_eq!((edges(&of_output), edges(&of_host)), (1, 1), "the host-node supports both");
    // Held or not, the output counts nothing of its own while its host-node lives.
    own.anchors.store(1, Ordering::SeqCst);
    settle_output(&h, 0);
    assert_eq!((edges(&of_output), edges(&of_host)), (1, 1));

    become_ghost(&h);
    settle_output(&h, 0);
    assert_eq!((edges(&of_output), edges(&of_host)), (2, 1), "it does once its host-node is a ghost");
    settle_now(&h);
    assert_eq!(edges(&of_output), 1, "and alone once that has let go of it");
    let later: SourceHandle<u32> = reader_of_part(&h, Some(0));
    assert_eq!(edges(&later), 1, "a reader made later counts the same");

    // Its last handle goes, and one comes again.
    own.anchors.store(0, Ordering::SeqCst);
    settle_output(&h, 0);
    assert_eq!((edges(&of_output), blocked(&of_output)), (0, 0));
    own.anchors.store(1, Ordering::SeqCst);
    settle_output(&h, 0);
    assert_eq!(edges(&of_output), 1);
    // Scoped, it blocks its readers once nothing holds it, whatever else does.
    own.scoped.store(true, Ordering::SeqCst);
    settle_output(&h, 0);
    assert_eq!((edges(&of_output), blocked(&of_output)), (1, 0));
    own.anchors.store(0, Ordering::SeqCst);
    settle_output(&h, 0);
    assert_eq!((edges(&of_output), blocked(&of_output)), (0, 1));
}

#[test]
fn a_node_that_writes_a_ghosts_living_output_supports_its_readers() {
    let _op: Operation = crate::engine::lifetime::op::enter();
    let host: SourceHandle<()> = host_of_one_output();
    let h: NodeRef = host.node.erased();
    let reader: SourceHandle<u32> = reader_of_part(&h, Some(0));
    let r: NodeRef = reader.node.erased();
    let _writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&h),
        crate::api::options::Policies::new(),
    );
    assert_eq!(h.lifetime().supporting_writers(), 1);
    become_ghost(&h);
    settle_now(&h);
    assert_eq!(count(&r.lifetime().support_edges), 1, "a supported writer of the ghost counts");
}

#[test]
fn a_rise_from_zero_marks_the_count_until_it_is_done() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    n.lifetime().anchors.store(0, Ordering::SeqCst);
    let seen: std::cell::Cell<usize> = std::cell::Cell::new(0);
    add_anchors(n.lifetime(), 2, || {
        seen.set(n.lifetime().anchors.load(Ordering::SeqCst));
        n.clone()
    });
    assert!(RISING != 0 && seen.get() & RISING != 0, "the rise is under way while the node is brought in line");
    assert_eq!(seen.get() & !RISING, 2);
    assert_eq!(n.lifetime().anchors.load(Ordering::SeqCst), 2, "and done once it has");
    // Onto anchors already there, nothing rises.
    let called: std::cell::Cell<bool> = std::cell::Cell::new(false);
    add_anchors(n.lifetime(), 3, || {
        called.set(true);
        n.clone()
    });
    assert!(!called.get());
    assert_eq!(n.lifetime().anchors.load(Ordering::SeqCst), 5);
    before.restore(n.as_node());
}

#[test]
fn a_walk_remembers_every_node_it_visited_however_many() {
    let mut seen: Seen = Seen::default();
    let ids: Vec<NodeId> = (0..SEEN_INLINE * 2).map(|_: usize| crate::engine::graph::ids::next_node_id()).collect();
    for (at, id) in ids.iter().enumerate() {
        assert!(seen.insert(*id), "{at} is new");
        assert!(!seen.insert(*id), "{at} again");
        assert!(ids[..at].iter().all(|before: &NodeId| !seen.insert(*before)), "those before {at} are known");
    }
}

#[test]
fn a_walk_goes_below_a_node_only_through_the_nodes_support_can_reach() {
    let (target, scoped, writer): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (t, s): (NodeRef, NodeRef) = (target.node.erased(), scoped.node.erased());
    let w_handle: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        &[t.clone(), s.clone()],
        crate::api::options::Policies::new(),
    );
    let w: NodeRef = w_handle.node.erased();
    let _ = writer;
    let (before_t, before_s, before_w): (Counts, Counts, Counts) =
        (Counts::of(t.as_node()), Counts::of(s.as_node()), Counts::of(w.as_node()));
    let scoped_before: bool = s.lifetime().scoped.load(Ordering::SeqCst);
    let ids = |nodes: &[NodeRef]| -> Vec<NodeId> { nodes.iter().map(|node: &NodeRef| node.identity().id).collect() };
    s.lifetime().scoped.store(true, Ordering::SeqCst);
    let mut out: Vec<NodeRef> = Vec::new();
    out_edges(w.as_node(), &mut w.scheduling().lock(), &mut out);
    assert_eq!(ids(&out), vec![t.identity().id], "a scoped target is not reached; a plain one is");
    // Nothing already in the list is looked at or dropped.
    let mut kept: Vec<NodeRef> = vec![s.clone()];
    out_edges(w.as_node(), &mut w.scheduling().lock(), &mut kept);
    assert_eq!(ids(&kept), vec![s.identity().id, t.identity().id]);
    s.lifetime().scoped.store(scoped_before, Ordering::SeqCst);
    before_w.restore(w.as_node());
    before_s.restore(s.as_node());
    before_t.restore(t.as_node());
}

#[test]
fn a_cascade_mark_lifts_once_nothing_below_it_lags_or_is_marked() {
    let (target, other): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (t, o): (NodeRef, NodeRef) = (target.node.erased(), other.node.erased());
    let w_handle: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let w: NodeRef = w_handle.node.erased();
    let _ = &o;
    let (before_t, before_w): (Counts, Counts) = (Counts::of(t.as_node()), Counts::of(w.as_node()));
    // Not marked: nothing to lift.
    reset(w.as_node(), SUPPORTED);
    reset(t.as_node(), SUPPORTED);
    assert!(!lift(&w));
    // Marked, with what it reaches settled: the mark goes.
    reset(w.as_node(), SUPPORTED | INFLIGHT);
    assert!(lift(&w));
    assert_eq!(flags_of(w.lifetime()), SUPPORTED);
    // Marked below too: it stays until that lifts.
    reset(w.as_node(), SUPPORTED | INFLIGHT);
    reset(t.as_node(), SUPPORTED | INFLIGHT);
    assert!(!lift(&w));
    assert_eq!(flags_of(w.lifetime()), SUPPORTED | INFLIGHT);
    // What it reaches lags its counts: not lifted either.
    reset(t.as_node(), 0);
    t.lifetime().support_edges.store(1, Ordering::SeqCst);
    t.lifetime().anchors.store(0, Ordering::SeqCst);
    assert!(!lift(&w));
    // Not lagging, though not supported: lifted.
    t.lifetime().support_edges.store(0, Ordering::SeqCst);
    assert!(lift(&w));
    before_w.restore(w.as_node());
    before_t.restore(t.as_node());
}

#[test]
fn a_node_lags_its_counts_only_while_unflagged_and_counted_live() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    // Flags, anchors and edges, and whether the node is behind its counts.
    for (flags, anchors, edges, behind) in [
        (0, 0, 0, false),
        (0, 1, 0, true),
        (0, 0, 1, true),
        (SUPPORTED, 1, 1, false),
        (SUPPORTED, 0, 0, false),
        (INFLIGHT, 0, 1, true),
    ] {
        counted(n.as_node(), anchors, edges, 0, false, flags);
        assert_eq!(crossing_up_pending(n.as_node()), behind, "flags {flags}, {anchors} anchors, {edges} edges");
    }
    before.restore(n.as_node());
    n.lifetime().scoped.store(false, Ordering::SeqCst);
}

#[test]
fn settling_a_node_brings_its_flags_in_line_with_its_counts() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    let _op: Operation = crate::engine::lifetime::op::enter();
    for (edges, flags) in [(1, SUPPORTED), (0, 0)] {
        counted(n.as_node(), 0, edges, 0, false, SUPPORTED - flags);
        settle_now(&n);
        assert_eq!(flags_of(n.lifetime()), flags, "{edges} edges");
    }
    before.restore(n.as_node());
}

#[test]
fn a_rise_walks_below_a_marked_node_and_brings_up_what_lags_there() {
    let (node, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    p.scheduling().lock().subscribers.insert(c.identity().id, SubNode::NODE, Arc::downgrade(&c));
    for (mark, up) in [(INFLIGHT, SUPPORTED), (0, 0)] {
        counted(p.as_node(), 1, 0, 0, false, SUPPORTED | mark);
        counted(c.as_node(), 0, 1, 0, false, 0);
        rise_walk(std::slice::from_ref(&p));
        assert_eq!(flags_of(c.lifetime()), up, "a parent marked {mark}");
        assert_eq!(flags_of(p.lifetime()), SUPPORTED, "nothing below lags, so the walk lifts the mark");
    }
    p.scheduling().lock().subscribers.clear();
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}

#[test]
fn lifting_marks_goes_on_to_the_marked_nodes_that_waited_for_the_one_lifted() {
    let (target, other): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (t, o): (NodeRef, NodeRef) = (target.node.erased(), other.node.erased());
    let w_handle: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let w: NodeRef = w_handle.node.erased();
    let (before_t, before_w, before_o): (Counts, Counts, Counts) =
        (Counts::of(t.as_node()), Counts::of(w.as_node()), Counts::of(o.as_node()));
    // The writer's mark waited for the target's; `o` is marked and written by nobody.
    reset(w.as_node(), INFLIGHT);
    reset(t.as_node(), SUPPORTED | INFLIGHT);
    reset(o.as_node(), SUPPORTED | INFLIGHT);
    lift_marks(vec![Arc::downgrade(&t)]);
    assert_eq!(flags_of(t.lifetime()), SUPPORTED, "the mark goes");
    assert_eq!(flags_of(w.lifetime()), 0, "and the one that waited for it");
    assert_eq!(flags_of(o.lifetime()), SUPPORTED | INFLIGHT, "no other");
    // A mark that cannot lift yet stays, and holds back those above it.
    let below: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let b: NodeRef = below.node.erased();
    let before_b: Counts = Counts::of(b.as_node());
    reset(w.as_node(), SUPPORTED | INFLIGHT);
    reset(t.as_node(), SUPPORTED | INFLIGHT);
    reset(b.as_node(), INFLIGHT);
    lift_marks(vec![Arc::downgrade(&b)]);
    assert_eq!(flags_of(b.lifetime()), INFLIGHT, "what it reaches is marked still");
    assert_eq!(flags_of(t.lifetime()), SUPPORTED | INFLIGHT);
    before_b.restore(b.as_node());
    before_o.restore(o.as_node());
    before_w.restore(w.as_node());
    before_t.restore(t.as_node());
}

#[test]
fn a_crossing_counts_every_node_it_reaches() {
    let target: SourceHandle<u32> = source();
    let t: NodeRef = target.node.erased();
    let (writer, p): (SourceHandle<u32>, NodeRef) = writes_into(&t);
    let (child, member, other): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (c, m, o): (NodeRef, NodeRef, NodeRef) = (child.node.erased(), member.node.erased(), other.node.erased());
    let all: [&NodeRef; 5] = [&p, &t, &c, &m, &o];
    let before: Vec<Counts> = all.iter().map(|node: &&NodeRef| Counts::of(node.as_node())).collect();
    let registered: bool = p.scheduling().lock().registered;
    {
        let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
        sched.registered = true;
        sched.subscribers.insert(c.identity().id, crate::access::sub_nodes::SubNode::NODE, Arc::downgrade(&c));
        sched.creations_mut().generation.push(m.clone());
    }
    let ids =
        |reached: &[NodeRef]| -> Vec<NodeId> { reached.iter().map(|node: &NodeRef| node.identity().id).collect() };
    let sub = |id: usize| -> NodeId { all[id].identity().id };
    // A fall with one entry already reached: the child, the creation and the target lose an edge.
    counted(p.as_node(), 0, 0, 0, false, SUPPORTED);
    reset(c.as_node(), SUPPORTED);
    counted(c.as_node(), 0, 1, 0, false, SUPPORTED);
    counted(m.as_node(), 0, 1, 0, false, SUPPORTED | BY_CREATOR);
    counted(t.as_node(), 0, 1, 0, false, SUPPORTED);
    let mut reached: Vec<NodeRef> = vec![o.clone()];
    let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
    assert!(apply(&p, &mut sched, (false, false), &mut reached));
    assert_eq!(flags_of(p.lifetime()), 0, "it is no longer supported");
    assert_eq!(ids(&reached), vec![sub(4), sub(2), sub(3), sub(1)]);
    assert_eq!(
        [c.as_node(), m.as_node(), t.as_node()].map(|node: &dyn AnyNode| count(&node.lifetime().support_edges)),
        [0, 0, 0],
        "each lost the edge"
    );
    assert_eq!(flags_of(m.lifetime()), SUPPORTED, "the creation lost only the creator's hold");
    // A rise counts the same nodes back, and gives the creation the creator's hold again.
    reached.clear();
    counted(c.as_node(), 0, 0, 0, false, SUPPORTED);
    counted(m.as_node(), 0, 0, 0, false, SUPPORTED);
    counted(t.as_node(), 0, 0, 0, false, SUPPORTED);
    assert!(apply(&p, &mut sched, (true, false), &mut reached));
    assert_eq!(flags_of(p.lifetime()), SUPPORTED);
    assert_eq!(ids(&reached), vec![sub(2), sub(3), sub(1)]);
    assert_eq!(
        [c.as_node(), m.as_node(), t.as_node()].map(|node: &dyn AnyNode| count(&node.lifetime().support_edges)),
        [1, 1, 1]
    );
    assert_eq!(flags_of(m.lifetime()), SUPPORTED | BY_CREATOR);
    // Reaching only nodes already up leaves no mark; a creation already held is not counted twice.
    assert_eq!(flags_of(p.lifetime()) & INFLIGHT, 0, "nothing it reached is still down");
    assert!(!apply(&p, &mut sched, (true, false), &mut reached), "nothing changed");
    sched.registered = registered;
    sched.creations_mut().generation.clear();
    sched.subscribers.clear();
    drop(sched);
    for (node, counts) in all.iter().zip(&before) {
        counts.restore(node.as_node());
    }
    drop(writer);
}

#[test]
fn a_crossing_up_marks_its_node_while_a_node_it_reaches_is_marked() {
    let (node, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    p.scheduling().lock().subscribers.insert(
        c.identity().id,
        crate::access::sub_nodes::SubNode::NODE,
        Arc::downgrade(&c),
    );
    // The child is up already: what it reaches may not be, unless it is scoped, which reaches nothing.
    for (marks, scoped, marked) in [(0, false, 0), (INFLIGHT, false, INFLIGHT), (INFLIGHT, true, 0)] {
        counted(p.as_node(), 0, 0, 0, false, 0);
        counted(c.as_node(), 0, 1, 0, scoped, SUPPORTED | marks);
        let mut reached: Vec<NodeRef> = Vec::new();
        assert!(apply(&p, &mut p.scheduling().lock(), (true, false), &mut reached));
        assert_eq!(flags_of(p.lifetime()) & INFLIGHT, marked, "marks {marks}, scoped {scoped}");
    }
    p.scheduling().lock().subscribers.clear();
    counted(c.as_node(), 0, 0, 0, false, 0);
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}

#[test]
fn a_fall_whose_node_is_reached_meanwhile_leaves_it_supported_and_reaches_nothing() {
    let (node, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    p.scheduling().lock().subscribers.insert(
        c.identity().id,
        crate::access::sub_nodes::SubNode::NODE,
        Arc::downgrade(&c),
    );
    // The caller read no count and settles a fall, and by then an edge may have been added.
    for (edges, falls) in [(1, false), (0, true)] {
        counted(p.as_node(), 0, edges, 0, false, SUPPORTED);
        counted(c.as_node(), 0, 1, 0, false, SUPPORTED);
        let mut reached: Vec<NodeRef> = Vec::new();
        apply(&p, &mut p.scheduling().lock(), (false, false), &mut reached);
        assert_eq!(flags_of(p.lifetime()), if falls { 0 } else { SUPPORTED }, "{edges} edges");
        assert_eq!(reached.len(), usize::from(falls), "the child keeps its edge if its parent stays");
        assert_eq!(count(&c.lifetime().support_edges), i64::from(!falls));
    }
    p.scheduling().lock().subscribers.clear();
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}

#[test]
fn a_node_that_blocks_or_unblocks_alone_is_never_marked_for_what_it_reaches() {
    let (node, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    {
        let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
        sched.subscribers.insert(c.identity().id, crate::access::sub_nodes::SubNode::NODE, Arc::downgrade(&c));
    }
    // The child is down and not scoped: a rise would mark the node, a change of blocking does not.
    for was_live in [false, true] {
        counted(p.as_node(), 0, 0, 0, false, if was_live { SUPPORTED } else { 0 });
        counted(c.as_node(), 0, 0, 0, false, 0);
        let mut reached: Vec<NodeRef> = Vec::new();
        let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
        assert!(apply(&p, &mut sched, (was_live, true), &mut reached));
        assert_eq!(flags_of(p.lifetime()) & INFLIGHT, 0, "was live: {was_live}");
        assert_eq!(count(&c.lifetime().blocking_parents), 1, "the child counts the block");
    }
    p.scheduling().lock().subscribers.clear();
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}
