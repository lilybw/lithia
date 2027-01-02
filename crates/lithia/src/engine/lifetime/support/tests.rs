// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::SourceHandle;
use crate::api::options::{Options, Policies};
use crate::engine::fixtures::SITE;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::OutputLifetime;
use crate::engine::graph::node::{AnyNode, NodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{add_anchors, count, end, flags_of, has_ended, is_live, settle_one};
use crate::engine::lifetime::support::edges::{
    add_writer, count_creation_edge, count_parent_edge, creation_lost, settle_output, writer_freed,
};
use crate::engine::lifetime::support::flags::{
    BLOCKS, BY_CREATOR, ENDS_WITH_NEXT_EMISSION, HANDLES_WATCHED, LAST_EMISSION_OUT, SUPPORTED,
};
use crate::expand::options::DefaultComparator;
use crate::expand::outputs::{OutputDecl, OutputIndex, output_decl};

/// A source node, which needs no runtime, anchored by its handle.
fn source() -> SourceHandle<u32> {
    crate::engine::fixtures::source()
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
    let cases: [(u32, i64, i64); 4] = [(0, 0, 0), (SUPPORTED, 1, 0), (BLOCKS, 0, 1), (SUPPORTED | BLOCKS, 1, 1)];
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
    let cases: [(u32, i64, u32); 3] = [(0, 0, 0), (SUPPORTED, 1, BY_CREATOR), (BLOCKS, 0, 0)];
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
    assert!(!n.lifetime().support.lock().is_some());
    *n.lifetime().support.lock() = Some(n.clone());
    assert!(n.lifetime().support.lock().is_some());
    n.lifetime().support.lock().take();
    assert!(!n.lifetime().support.lock().is_some());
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
fn a_node_is_live_by_an_anchor_or_by_an_edge_unless_it_is_scoped_or_blocked() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    // Anchors, edges, blocked, scoped, and whether the node is live.
    let cases: [(usize, i64, i64, bool, bool); 7] = [
        (0, 0, 0, false, false),
        (1, 0, 0, false, true),
        (2, 3, 0, true, true),
        (0, 1, 0, false, true),
        (0, 1, 0, true, false),
        (0, 1, 1, false, false),
        (0, 0, 1, false, false),
    ];
    for (anchors, edges, blocked, scoped, live) in cases {
        counted(n.as_node(), anchors, edges, blocked, scoped, 0);
        assert_eq!(is_live(n.as_node()), live, "{anchors} anchors, {edges} edges, {blocked} blocked, scoped {scoped}");
    }
    before.restore(n.as_node());
    n.lifetime().scoped.store(false, Ordering::SeqCst);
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
    assert!(is_live(n.as_node()));
    become_ghost(&n);
    assert!(!is_live(n.as_node()));
    // Scoped, blocked and with no other edge: a node that may write it counts all the same.
    counted(n.as_node(), 1, 0, 1, true, 0);
    n.lifetime().writing_nodes.lock().get_or_insert_with(Box::default).supporting = 1;
    assert!(is_live(n.as_node()));
    *n.lifetime().writing_nodes.lock() = None;
    assert!(!is_live(n.as_node()));
    n.lifetime().scoped.store(false, Ordering::SeqCst);
}

/// A source node that hosts one output, held by its handle alone.
fn host_of_one_output() -> SourceHandle<()> {
    let own: Options<u32> = Options::new(Policies::new());
    let output: OutputDecl = output_decl(&SITE, OutputIndex::new(0), Some(0), own, |_: DefaultComparator<u32>| None);
    crate::engine::fixtures::source_host((), output)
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
    settle_one(&h, &mut Vec::new());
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
    settle_one(&h, &mut Vec::new());
    assert_eq!(count(&r.lifetime().support_edges), 1, "a supported writer of the ghost counts");
}

#[test]
fn a_node_ends_once_nothing_holds_it_and_an_anchor_brings_none_back() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    let _op: Operation = crate::engine::lifetime::op::enter();
    // The flags, the edges, and the flags it is left with: one that is to end with its next emission goes on once held.
    for (flags, edges, settled) in [
        (SUPPORTED, 1, SUPPORTED),
        (SUPPORTED, 0, HANDLES_WATCHED),
        (0, 1, 0),
        (SUPPORTED | ENDS_WITH_NEXT_EMISSION, 1, SUPPORTED),
    ] {
        counted(n.as_node(), 0, edges, 0, false, flags);
        settle_one(&n, &mut Vec::new());
        assert_eq!(flags_of(n.lifetime()), settled, "flags {flags}, {edges} edges");
    }
    for (flags, held) in [(SUPPORTED, SUPPORTED), (SUPPORTED | ENDS_WITH_NEXT_EMISSION, SUPPORTED), (0, 0)] {
        counted(n.as_node(), 0, 0, 0, false, flags);
        add_anchors(n.lifetime(), 2, || n.clone());
        assert_eq!(flags_of(n.lifetime()), held, "flags {flags}");
        assert_eq!(n.lifetime().anchors.load(Ordering::SeqCst), 2);
    }
    before.restore(n.as_node());
}

#[test]
fn an_end_counts_on_every_node_it_reaches() {
    let target: SourceHandle<u32> = source();
    let t: NodeRef = target.node.erased();
    let writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let (child, member): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let [p, c, m]: [NodeRef; 3] = [&writer, &child, &member].map(|handle: &SourceHandle<u32>| handle.node.erased());
    let all: [&NodeRef; 4] = [&p, &t, &c, &m];
    let before: [Counts; 4] = all.map(|node: &NodeRef| Counts::of(node.as_node()));
    let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
    sched.subscribers.insert(c.identity().id, SubNode::NODE, Arc::downgrade(&c));
    sched.creations_mut().generation.push(m.clone());
    // Flags, blocked, scoped, and whether its children are blocked and it stops what it still does.
    for (flags, blocked, scoped, stops) in [
        (SUPPORTED, 0, false, false),
        (SUPPORTED, 1, false, true),
        (SUPPORTED, 0, true, true),
        (SUPPORTED | LAST_EMISSION_OUT, 0, false, true),
    ] {
        counted(p.as_node(), 0, 0, blocked, scoped, flags);
        counted(c.as_node(), 0, 1, 0, false, SUPPORTED);
        counted(m.as_node(), 0, 1, 0, false, SUPPORTED | BY_CREATOR);
        counted(t.as_node(), 0, 1, 0, false, SUPPORTED);
        let mut reached: Vec<NodeRef> = Vec::new();
        assert_eq!(end(p.as_node(), &mut sched, &mut reached), stops);
        assert!(has_ended(p.lifetime()));
        let ids: Vec<NodeId> = reached.iter().map(|node: &NodeRef| node.identity().id).collect();
        assert_eq!(ids, [&c, &m, &t].map(|node: &NodeRef| node.identity().id));
        for node in [&c, &m, &t] {
            assert_eq!(count(&node.lifetime().support_edges), 0, "each lost the edge");
        }
        assert_eq!(count(&c.lifetime().blocking_parents), i64::from(scoped || blocked > 0));
        assert_eq!(flags_of(m.lifetime()), SUPPORTED, "the creation lost only the creator's hold");
    }
    sched.creations_mut().generation.clear();
    sched.subscribers.clear();
    drop(sched);
    p.lifetime().scoped.store(false, Ordering::SeqCst);
    p.lifetime().constant.store(false, Ordering::SeqCst);
    for (node, counts) in all.iter().zip(&before) {
        counts.restore(node.as_node());
    }
}
