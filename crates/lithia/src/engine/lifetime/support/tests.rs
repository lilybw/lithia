// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::SourceHandle;
use crate::api::options::{Options, Policies};
use crate::api::site::SupportHeldCounter;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::OutputLifetime;
use crate::engine::graph::node::{AnyNode, NodeRef, WeakNodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{
    apply, count, crossing_up_pending, derive_support_flags, flags_lag_counts, flags_of, is_anchor, is_held,
    settle_now, settle_one, unread,
};
use crate::engine::lifetime::support::edges::{
    add_writer, count_creation_edge, count_parent_edge, creation_lost, lost_creator, settle_output, writer_freed,
};
use crate::engine::lifetime::support::flags::{
    BLOCKS, BY_CREATOR, CLAIMED, DOWNSTREAM_OF_TARGET, DOWNSTREAM_OF_TARGET_DONE, INFLIGHT, LOOPED, LOST_CREATOR,
    SUPPORTED, UPSTREAM_OF_WRITER,
};
use crate::engine::lifetime::support::marks::{lift, lift_marks};
use crate::engine::lifetime::support::rise::{
    SEEN_INLINE, Seen, add_anchors, flag_if_claimed, out_edges, rise_walk, wait_flagged,
};
use crate::engine::lifetime::support::trial::{
    ClaimResult, Member, Trial, TrialOutcome, attempt, claim, keep_reached, needs_trial, release, trials,
};
use crate::engine::lifetime::support::{OWED_FALL, OWED_SETTLE, RISING};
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
fn a_new_edge_counts_what_its_parent_is_and_passes_on_its_marks() {
    let (parent, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (parent.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    let marked: u32 = DOWNSTREAM_OF_TARGET | DOWNSTREAM_OF_TARGET_DONE;
    // What the parent is, the edges and blocks the child counts, and the flags it ends with.
    let cases: [(u32, i64, i64, u32); 6] = [
        (0, 0, 0, 0),
        (SUPPORTED, 1, 0, 0),
        (BLOCKS, 0, 1, 0),
        (DOWNSTREAM_OF_TARGET, 0, 0, marked),
        (SUPPORTED | BLOCKS | DOWNSTREAM_OF_TARGET, 1, 1, marked),
        (UPSTREAM_OF_WRITER | BY_CREATOR, 0, 0, 0),
    ];
    for (parent_flags, edges, blocked, flags) in cases {
        reset(p.as_node(), parent_flags);
        reset(c.as_node(), 0);
        count_parent_edge(c.lifetime(), p.as_node(), None);
        let counted: (i64, i64, u32) =
            (count(&c.lifetime().support_edges), count(&c.lifetime().blocking_parents), flags_of(c.lifetime()));
        assert_eq!(counted, (edges, blocked, flags), "a parent marked {parent_flags}");
    }
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}

#[test]
fn a_new_member_counts_what_its_creator_is_and_passes_on_its_marks() {
    let (creator, member): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (k, m): (NodeRef, NodeRef) = (creator.node.erased(), member.node.erased());
    let (before_k, before_m): (Counts, Counts) = (Counts::of(k.as_node()), Counts::of(m.as_node()));
    let marked: u32 = DOWNSTREAM_OF_TARGET | DOWNSTREAM_OF_TARGET_DONE;
    // What the creator is, the edges the member counts, and the flags it ends with.
    let cases: [(u32, i64, u32); 5] = [
        (0, 0, 0),
        (SUPPORTED, 1, BY_CREATOR),
        (DOWNSTREAM_OF_TARGET, 0, marked),
        (SUPPORTED | DOWNSTREAM_OF_TARGET, 1, BY_CREATOR | marked),
        (BLOCKS | UPSTREAM_OF_WRITER, 0, 0),
    ];
    for (creator_flags, edges, flags) in cases {
        reset(k.as_node(), creator_flags);
        reset(m.as_node(), 0);
        count_creation_edge(m.lifetime(), k.lifetime());
        let counted: (i64, u32) = (count(&m.lifetime().support_edges), flags_of(m.lifetime()));
        assert_eq!(counted, (edges, flags), "a creator marked {creator_flags}");
    }
    before_k.restore(k.as_node());
    before_m.restore(m.as_node());
}

#[test]
fn a_creation_its_creator_lets_go_of_takes_back_its_edge_once() {
    let member: SourceHandle<u32> = source();
    let m: NodeRef = member.node.erased();
    let before: Counts = Counts::of(m.as_node());
    reset(m.as_node(), BY_CREATOR);
    m.lifetime().support_edges.store(1, Ordering::SeqCst);
    creation_lost(m.lifetime());
    assert_eq!((count(&m.lifetime().support_edges), flags_of(m.lifetime())), (0, LOST_CREATOR));
    // With no creation edge counted, nothing is taken back.
    creation_lost(m.lifetime());
    assert_eq!((count(&m.lifetime().support_edges), flags_of(m.lifetime())), (0, LOST_CREATOR));
    reset(m.as_node(), SUPPORTED);
    creation_lost(m.lifetime());
    assert_eq!((count(&m.lifetime().support_edges), flags_of(m.lifetime())), (0, SUPPORTED));
    before.restore(m.as_node());
}

#[test]
fn a_node_its_creator_let_go_of_settles_the_edge_it_lost_once() {
    let member: SourceHandle<u32> = source();
    let m: NodeRef = member.node.erased();
    let before: Counts = Counts::of(m.as_node());
    let _op: Operation = crate::engine::lifetime::op::enter();
    // The flags it starts with, what it settles, the edges left of one, and what it counted.
    let cases: [(u32, bool, i64, u64); 4] = [
        (LOST_CREATOR, true, 1, 1),
        (BY_CREATOR, true, 0, 1),
        (LOST_CREATOR | BY_CREATOR, true, 0, 1),
        (0, false, 1, 0),
    ];
    for (flags, settles, edges, falls) in cases {
        reset(m.as_node(), flags);
        m.lifetime().support_edges.store(1, Ordering::SeqCst);
        let falls_before: u64 = crate::engine::lifetime::op::falls();
        assert_eq!(lost_creator(m.lifetime()), settles, "flags {flags}");
        assert_eq!(count(&m.lifetime().support_edges), edges, "edges after {flags}");
        assert_eq!(flags_of(m.lifetime()) & (LOST_CREATOR | BY_CREATOR), 0, "flags after {flags}");
        assert_eq!(crate::engine::lifetime::op::falls() - falls_before, falls, "falls after {flags}");
    }
    before.restore(m.as_node());
}

#[test]
fn a_trial_notes_that_a_claimed_creator_let_go_of_creations() {
    let trial: Trial = Trial::new();
    assert!(!trial.edges_lost_since_walk.load(Ordering::SeqCst));
    trial.lost_edges();
    assert!(trial.edges_lost_since_walk.load(Ordering::SeqCst));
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
        let falls_before: u64 = crate::engine::lifetime::op::falls();
        writer_freed(w.as_node(), registered);
        let fell: u64 = crate::engine::lifetime::op::falls() - falls_before;
        assert_eq!(
            (count(&t.lifetime().support_edges), fell),
            (edges, u64::from(edges == 0)),
            "{registered} {writer_flags}"
        );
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

/// Clears what a trial's claim of `node` set, as the trial's release would.
fn unclaim(node: &NodeRef) {
    node.scheduling().lock().claim = None;
    *node.lifetime().trial.lock() = None;
}

/// `claim`, except that a holder the trial wrongly waits for lets go after a while instead of hanging the test.
fn claim_safely(node: &NodeRef, trial: &Arc<Trial>) -> ClaimResult {
    let guard: NodeRef = node.clone();
    let done: Arc<crate::engine::sync::AtomicBool> = Arc::default();
    let stop: Arc<crate::engine::sync::AtomicBool> = done.clone();
    let releaser: std::thread::JoinHandle<()> = std::thread::spawn(move || {
        for _ in 0..20 {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        guard.scheduling().lock().claim = None;
    });
    let answer: ClaimResult = claim(node, trial);
    done.store(true, Ordering::SeqCst);
    releaser.join().unwrap();
    answer
}

/// Whether `claim` found `node` claimed by `other` and gave way to it.
fn gives_way_to(node: &NodeRef, trial: &Arc<Trial>, other: &Arc<Trial>) -> bool {
    node.scheduling().lock().claim = Some(other.clone());
    let answer: bool =
        matches!(claim_safely(node, trial), ClaimResult::YieldToOlder(held) if Arc::ptr_eq(&held, other));
    node.scheduling().lock().claim = None;
    answer
}

#[test]
fn a_trial_claims_a_supported_node_once_and_reads_its_counts_and_looped_out_edges() {
    let (target, other, writer): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (t, o, w): (NodeRef, NodeRef, NodeRef) = (target.node.erased(), other.node.erased(), writer.node.erased());
    let (before_t, before_o, before_w): (Counts, Counts, Counts) =
        (Counts::of(t.as_node()), Counts::of(o.as_node()), Counts::of(w.as_node()));
    let trial: Arc<Trial> = Arc::new(Trial::new());
    // Nothing supports it: nothing to claim.
    reset(t.as_node(), UPSTREAM_OF_WRITER);
    assert!(matches!(claim(&t, &trial), ClaimResult::NotEligible));
    assert!(t.scheduling().lock().claim.is_none() && flags_of(t.lifetime()) & CLAIMED == 0);
    // Supported and not on a loop, it is claimed with its edge count; a second claim of it is a skip.
    reset(t.as_node(), SUPPORTED);
    t.lifetime().anchors.store(0, Ordering::SeqCst);
    t.lifetime().support_edges.store(3, Ordering::SeqCst);
    let ClaimResult::Claimed(member) = claim(&t, &trial) else { panic!("a supported node is claimed") };
    assert_eq!((member.anchored, member.edges, member.out.len()), (false, 3, 0));
    assert_eq!(flags_of(t.lifetime()), SUPPORTED | CLAIMED);
    assert!(t.scheduling().lock().claim.as_ref().is_some_and(|held: &Arc<Trial>| Arc::ptr_eq(held, &trial)));
    assert!(matches!(claim_safely(&t, &trial), ClaimResult::NotEligible), "its own claim");
    unclaim(&t);

    // A node that writes looped nodes reaches them, unless an anchor keeps it anyway.
    let writer_of: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&o),
        crate::api::options::Policies::new(),
    );
    let x: NodeRef = writer_of.node.erased();
    let before_x: Counts = Counts::of(x.as_node());
    reset(o.as_node(), LOOPED);
    for (anchors, reaches) in [(0, 1), (1, 0)] {
        reset(x.as_node(), SUPPORTED);
        x.lifetime().anchors.store(anchors, Ordering::SeqCst);
        let ClaimResult::Claimed(member) = claim(&x, &trial) else { panic!("claimed") };
        assert_eq!((member.anchored, member.out.len()), (anchors > 0, reaches), "{anchors} anchors");
        unclaim(&x);
    }
    reset(o.as_node(), 0);
    reset(x.as_node(), SUPPORTED);
    x.lifetime().anchors.store(0, Ordering::SeqCst);
    let ClaimResult::Claimed(member) = claim(&x, &trial) else { panic!("claimed") };
    assert_eq!(member.out.len(), 0, "it reaches only looped nodes");
    unclaim(&x);

    // The nodes its runs created, that it counts an edge to, are reached; others are not.
    let (held, free): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (h, f): (NodeRef, NodeRef) = (held.node.erased(), free.node.erased());
    let (before_h, before_f): (Counts, Counts) = (Counts::of(h.as_node()), Counts::of(f.as_node()));
    reset(h.as_node(), LOOPED | BY_CREATOR);
    reset(f.as_node(), LOOPED);
    reset(w.as_node(), SUPPORTED);
    w.lifetime().anchors.store(0, Ordering::SeqCst);
    w.scheduling().lock().creations_mut().generation.extend([h.clone(), f.clone()]);
    let ClaimResult::Claimed(member) = claim(&w, &trial) else { panic!("claimed") };
    assert_eq!(member.out.iter().map(|n: &NodeRef| n.identity().id).collect::<Vec<_>>(), vec![h.identity().id]);
    unclaim(&w);
    w.scheduling().lock().creations_mut().generation.clear();
    before_h.restore(h.as_node());
    before_f.restore(f.as_node());

    before_x.restore(x.as_node());
    before_w.restore(w.as_node());
    before_o.restore(o.as_node());
    before_t.restore(t.as_node());
}

#[test]
fn a_trial_gives_way_to_an_older_one_that_holds_a_node() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    reset(n.as_node(), SUPPORTED);
    let (older, younger): (Arc<Trial>, Arc<Trial>) = (Arc::new(Trial::new()), Arc::new(Trial::new()));
    assert!(older.age < younger.age, "ages grow");
    assert!(gives_way_to(&n, &younger, &older));
    assert!(!gives_way_to(&n, &older, &younger), "an older trial waits for a younger one, which is not given way to");
    before.restore(n.as_node());
}

/// A candidate as `needs_trial` is asked about it: supported, on a loop, nothing outside counting it.
fn candidate(node: &NodeRef) -> Counts {
    let before: Counts = Counts::of(node.as_node());
    reset(node.as_node(), SUPPORTED | LOOPED);
    node.lifetime().anchors.store(0, Ordering::SeqCst);
    before
}

#[test]
fn a_candidate_needs_a_trial_only_while_the_loops_alone_count_it() {
    let (node, writer, creator): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (n, w, c): (NodeRef, NodeRef, NodeRef) = (node.node.erased(), writer.node.erased(), creator.node.erased());
    let (before_w, before_c): (Counts, Counts) = (Counts::of(w.as_node()), Counts::of(c.as_node()));
    let before: Counts = candidate(&n);
    assert!(needs_trial(&n));
    // Not supported, not on a loop, or one of the two alone, or an anchor.
    for flags in
        [0, SUPPORTED, LOOPED, SUPPORTED | DOWNSTREAM_OF_TARGET, SUPPORTED | UPSTREAM_OF_WRITER, LOOPED | BLOCKS]
    {
        reset(n.as_node(), flags);
        assert!(!needs_trial(&n), "flags {flags}");
    }
    reset(n.as_node(), SUPPORTED | LOOPED);
    n.lifetime().anchors.store(1, Ordering::SeqCst);
    assert!(!needs_trial(&n), "an anchor");
    n.lifetime().anchors.store(0, Ordering::SeqCst);
    assert!(needs_trial(&n));

    // A writer counts it from outside the loops unless it is supported on one, or is not supported.
    n.lifetime().writing_nodes.lock().get_or_insert_with(Box::default).nodes.push(Arc::downgrade(&w));
    for (flags, needs) in [
        (SUPPORTED, false),
        (SUPPORTED | DOWNSTREAM_OF_TARGET, false),
        (SUPPORTED | LOOPED, true),
        (LOOPED, true),
        (0, true),
    ] {
        reset(w.as_node(), flags);
        assert_eq!(needs_trial(&n), needs, "a writer marked {flags}");
    }
    *n.lifetime().writing_nodes.lock() = None;

    // So does the creator that holds it, if it counted an edge to it.
    let _: Option<WeakNodeRef> = n.lifetime().hold_in(Some(Arc::downgrade(&c)));
    for (own, creator_flags, needs) in [
        (SUPPORTED | LOOPED | BY_CREATOR, SUPPORTED, false),
        (SUPPORTED | LOOPED | BY_CREATOR, SUPPORTED | LOOPED, true),
        (SUPPORTED | LOOPED | BY_CREATOR, 0, false),
        (SUPPORTED | LOOPED, SUPPORTED, true),
    ] {
        reset(n.as_node(), own);
        reset(c.as_node(), creator_flags);
        assert_eq!(needs_trial(&n), needs, "{own} held by {creator_flags}");
    }
    let _: Option<WeakNodeRef> = n.lifetime().hold_in(None);
    before_c.restore(c.as_node());
    before_w.restore(w.as_node());
    before.restore(n.as_node());
}

#[test]
fn what_a_kept_member_reaches_is_kept() {
    let (a, b, c, d): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source(), source());
    let nodes: [NodeRef; 4] = [a.node.erased(), b.node.erased(), c.node.erased(), d.node.erased()];
    let member = |at: usize, out: &[usize]| -> Member {
        Member {
            node: nodes[at].clone(),
            anchored: false,
            edges: 0,
            out: out.iter().map(|to: &usize| nodes[*to].clone()).collect(),
            written: 0,
        }
    };
    // a reaches b, b reaches c and a again; d reaches nothing and nothing reaches it.
    let members: Vec<Member> = vec![member(0, &[1]), member(1, &[2, 0]), member(2, &[]), member(3, &[])];
    let index: HashMap<NodeId, usize> =
        nodes.iter().enumerate().map(|(at, node): (usize, &NodeRef)| (node.identity().id, at)).collect();
    let mut kept: Vec<bool> = vec![true, false, false, false];
    keep_reached(&members, &index, &mut kept);
    assert_eq!(kept, vec![true, true, true, false]);
    let mut none: Vec<bool> = vec![false; 4];
    keep_reached(&members, &index, &mut none);
    assert_eq!(none, vec![false; 4]);
}

/// A node that writes `to`, with the counts a trial reads: on a loop, held by nothing outside it.
fn writes_into(to: &NodeRef) -> (SourceHandle<u32>, NodeRef) {
    let writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(to),
        crate::api::options::Policies::new(),
    );
    let node: NodeRef = writer.node.erased();
    (writer, node)
}

#[test]
fn trials_let_go_of_every_candidate_that_needs_one_and_of_no_other() {
    let (first, second, lone): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (b1, b2, l): (NodeRef, NodeRef, NodeRef) = (first.node.erased(), second.node.erased(), lone.node.erased());
    let ((_w1, a1), (_w2, a2)): ((SourceHandle<u32>, NodeRef), (SourceHandle<u32>, NodeRef)) =
        (writes_into(&b1), writes_into(&b2));
    let all: [&NodeRef; 5] = [&a1, &b1, &a2, &b2, &l];
    let before: Vec<Counts> = all.iter().map(|node: &&NodeRef| Counts::of(node.as_node())).collect();
    for node in [&a1, &a2] {
        reset(node.as_node(), SUPPORTED | LOOPED);
        node.lifetime().anchors.store(0, Ordering::SeqCst);
    }
    for node in [&b1, &b2] {
        reset(node.as_node(), SUPPORTED | LOOPED);
        node.lifetime().anchors.store(0, Ordering::SeqCst);
        node.lifetime().support_edges.store(1, Ordering::SeqCst);
    }
    // Supported with nothing counting it, but on no loop: no trial may take it.
    reset(l.as_node(), SUPPORTED);
    l.lifetime().anchors.store(0, Ordering::SeqCst);
    trials(vec![a1.clone(), a2.clone(), l.clone()]);
    let live: Vec<bool> = all.iter().map(|node: &&NodeRef| flags_of(node.lifetime()) & SUPPORTED != 0).collect();
    assert_eq!(live, vec![false, false, false, false, true], "both chains were let go, and the lone node was not");
    for (node, counts) in all.iter().zip(&before) {
        counts.restore(node.as_node());
    }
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
        assert_eq!(is_anchor(n.as_node()), anchors & !RISING > 0, "{anchors} anchors");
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
    counted(n.as_node(), 0, 0, 0, false, LOOPED | CLAIMED | BY_CREATOR);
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
fn a_ghost_is_no_anchor_and_reached_by_no_support_but_that_of_its_writers() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    counted(n.as_node(), 1, 1, 0, false, 0);
    assert!(is_anchor(n.as_node()) && derive_support_flags(n.as_node()).0);
    become_ghost(&n);
    assert!(!is_anchor(n.as_node()) && !derive_support_flags(n.as_node()).0);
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
    settle_now(&h, false);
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
    let writer: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&h),
        crate::api::options::Policies::new(),
    );
    let w: NodeRef = writer.node.erased();
    assert_eq!(h.lifetime().supporting_writers(), 1);
    become_ghost(&h);
    settle_now(&h, false);
    assert_eq!(count(&r.lifetime().support_edges), 1, "a supported writer of the ghost counts");

    // On a loop through its reader, a trial finds that nothing outside it counts any of them.
    let before: [Counts; 2] = [Counts::of(w.as_node()), Counts::of(r.as_node())];
    for node in [&h, &w, &r] {
        node.lifetime().support_flags.fetch_or(LOOPED, Ordering::SeqCst);
    }
    w.lifetime().anchors.store(0, Ordering::SeqCst);
    r.lifetime().anchors.store(0, Ordering::SeqCst);
    r.scheduling().lock().subscribers.insert(w.identity().id, SubNode::NODE, Arc::downgrade(&w));
    r.lifetime().support_flags.fetch_or(SUPPORTED, Ordering::SeqCst);
    w.lifetime().support_edges.store(1, Ordering::SeqCst);
    // What its parents and creator counted before it was disposed of counts no more.
    h.lifetime().support_edges.fetch_add(3, Ordering::SeqCst);
    assert!(matches!(
        attempt(&Arc::new(Trial::new()), std::slice::from_ref(&w)),
        TrialOutcome::Done { flagged: false }
    ));
    let live = |node: &NodeRef| -> bool { flags_of(node.lifetime()) & SUPPORTED != 0 };
    assert!(!live(&h) && !live(&w) && !live(&r), "the loop is let go of");
    r.scheduling().lock().subscribers.clear();
    before[0].restore(w.as_node());
    before[1].restore(r.as_node());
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
    // Claimed by a trial below: it stays until the trial has settled that node.
    reset(t.as_node(), SUPPORTED | CLAIMED);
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
        (LOOPED, 0, 1, true),
        (CLAIMED, 0, 1, true),
    ] {
        counted(n.as_node(), anchors, edges, 0, false, flags);
        assert_eq!(crossing_up_pending(n.as_node()), behind, "flags {flags}, {anchors} anchors, {edges} edges");
    }
    before.restore(n.as_node());
    n.lifetime().scoped.store(false, Ordering::SeqCst);
}

#[test]
fn settling_a_node_brings_its_flags_in_line_and_names_a_candidate_only_after_a_fall_on_a_loop() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    let _op: Operation = crate::engine::lifetime::op::enter();
    // The counts say live, the flags do not: settling sets them.
    counted(n.as_node(), 0, 1, 0, false, 0);
    settle_now(&n, false);
    assert_eq!(flags_of(n.lifetime()) & SUPPORTED, SUPPORTED);
    // Whether a fall left the node supported on a loop with nothing outside counting it.
    for (flags, anchors, fell, candidate) in [
        (SUPPORTED | LOOPED, 0, true, true),
        (SUPPORTED | LOOPED, 0, false, false),
        (SUPPORTED | LOOPED, 1, true, false),
        (SUPPORTED | DOWNSTREAM_OF_TARGET, 0, true, false),
        (SUPPORTED, 0, true, false),
    ] {
        counted(n.as_node(), anchors, 1, 0, false, flags);
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        assert_eq!(settle_one(&n, fell, &mut reached), candidate, "flags {flags}, {anchors} anchors, fell {fell}");
    }
    before.restore(n.as_node());
    n.lifetime().scoped.store(false, Ordering::SeqCst);
}

#[test]
fn a_trial_a_node_is_flagged_by_is_waited_for_once_and_not_again() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    assert!(!wait_flagged(), "nothing flagged");
    // Not claimed: nothing to flag.
    reset(n.as_node(), SUPPORTED);
    assert!(!flag_if_claimed(n.lifetime()));
    // Claimed by a trial the node holds no record of: nothing to flag either.
    reset(n.as_node(), SUPPORTED | CLAIMED);
    *n.lifetime().trial.lock() = None;
    assert!(!flag_if_claimed(n.lifetime()));
    assert!(!wait_flagged());
    // Claimed by a trial: it is flagged, and a rise waits until it has carried the increment out.
    let trial: Arc<Trial> = Trial::fresh();
    *n.lifetime().trial.lock() = Some(trial.clone());
    // A record of a trial that has let go of its claim is no claim.
    reset(n.as_node(), SUPPORTED);
    assert!(!flag_if_claimed(n.lifetime()) && !trial.flagged.load(Ordering::SeqCst) && !wait_flagged());
    reset(n.as_node(), CLAIMED);
    assert!(flag_if_claimed(n.lifetime()));
    trial.carried_out.store(true, Ordering::SeqCst);
    assert!(wait_flagged());
    trial.flagged.store(false, Ordering::SeqCst);
    trial.carried_out.store(false, Ordering::SeqCst);
    reset(n.as_node(), SUPPORTED | CLAIMED);
    assert!(flag_if_claimed(n.lifetime()));
    assert!(trial.flagged.load(Ordering::SeqCst));
    trial.carried_out.store(true, Ordering::SeqCst);
    assert!(wait_flagged());
    assert!(!wait_flagged(), "each flag is waited for once");
    *n.lifetime().trial.lock() = None;
    before.restore(n.as_node());
}

#[test]
fn a_rises_walk_flags_the_trial_that_claimed_a_node_below_a_mark_and_waits_for_it() {
    let (node, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.as_node()), Counts::of(c.as_node()));
    p.scheduling().lock().subscribers.insert(c.identity().id, SubNode::NODE, Arc::downgrade(&c));
    counted(p.as_node(), 0, 1, 0, false, SUPPORTED | INFLIGHT);
    counted(c.as_node(), 0, 1, 0, false, SUPPORTED);
    let trial: Arc<Trial> = Trial::fresh();
    let ClaimResult::Claimed(member) = claim(&c, &trial) else { panic!("nothing else claims it") };
    // The trial let go of the child before another rise, whose mark the parent bears, counted an edge on it.
    c.lifetime().support_flags.fetch_and(!SUPPORTED, Ordering::SeqCst);
    let raised: [NodeRef; 1] = [p.clone()];
    let walk: std::thread::JoinHandle<usize> = std::thread::spawn(move || rise_walk(&raised));
    while !trial.flagged.load(Ordering::SeqCst) && !walk.is_finished() {
        std::thread::yield_now();
    }
    assert!(trial.flagged.load(Ordering::SeqCst), "the walk ended above a node that is down");
    release(&trial, &[member]);
    walk.join().unwrap();
    assert_eq!(flags_of(c.lifetime()), SUPPORTED);
    assert_eq!(flags_of(p.lifetime()), SUPPORTED, "nothing below lags, so the walk lifts the mark");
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
fn a_claimed_node_leaves_its_settling_and_its_fall_to_its_trial() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.as_node());
    for (fell, owed) in [(false, OWED_SETTLE), (true, OWED_SETTLE | OWED_FALL)] {
        n.scheduling().lock().claim = Some(Trial::fresh());
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        assert!(!settle_one(&n, fell, &mut reached), "a claimed node names no candidate");
        let mut sched: SchedulingLockGuard<'_> = n.scheduling().lock();
        assert_eq!(sched.owed_to_trial, owed, "a fall of {fell}");
        assert!(reached.is_empty(), "and settles nothing now");
        sched.owed_to_trial = 0;
        sched.claim = None;
    }
    before.restore(n.as_node());
}

#[test]
fn a_trial_cut_short_after_it_let_go_of_a_node_marks_those_it_still_holds() {
    let (held, dropped): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let nodes: [NodeRef; 2] = [held.node.erased(), dropped.node.erased()];
    let before: [Counts; 2] = [Counts::of(nodes[0].as_node()), Counts::of(nodes[1].as_node())];
    for (flagged, let_go, mark) in [(true, true, INFLIGHT), (true, false, 0), (false, true, 0)] {
        let trial: Arc<Trial> = Trial::fresh();
        let members: Vec<Member> = nodes
            .iter()
            .map(|node: &NodeRef| {
                counted(node.as_node(), 0, 1, 0, false, SUPPORTED);
                let ClaimResult::Claimed(member) = claim(node, &trial) else { panic!("nothing else claims it") };
                member
            })
            .collect();
        if let_go {
            nodes[1].lifetime().support_edges.store(0, Ordering::SeqCst);
            apply(&nodes[1], &mut nodes[1].scheduling().lock(), false, false, &mut Vec::new());
        }
        trial.flagged.store(flagged, Ordering::SeqCst);
        release(&trial, &members);
        let left: u32 = if let_go { 0 } else { SUPPORTED };
        assert_eq!(flags_of(nodes[0].lifetime()), SUPPORTED | mark, "flagged: {flagged}, let go: {let_go}");
        assert_eq!(flags_of(nodes[1].lifetime()), left, "flagged: {flagged}, let go: {let_go}");
    }
    for (node, before) in nodes.iter().zip(before) {
        before.restore(node.as_node());
    }
}

#[test]
fn a_crossing_counts_every_node_it_reaches_and_tells_which_of_them_it_let_fall() {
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
    let ids = |reached: &[(NodeRef, bool)]| -> Vec<(NodeId, bool)> {
        reached.iter().map(|(node, fell): &(NodeRef, bool)| (node.identity().id, *fell)).collect()
    };
    let sub = |id: usize| -> NodeId { all[id].identity().id };
    let falls_before: u64 = crate::engine::lifetime::op::falls();
    // A fall with one entry already reached: the child, the creation and the target lose an edge.
    counted(p.as_node(), 0, 0, 0, false, SUPPORTED);
    reset(c.as_node(), SUPPORTED);
    counted(c.as_node(), 0, 1, 0, false, SUPPORTED);
    counted(m.as_node(), 0, 1, 0, false, SUPPORTED | BY_CREATOR);
    counted(t.as_node(), 0, 1, 0, false, SUPPORTED);
    let mut reached: Vec<(NodeRef, bool)> = vec![(o.clone(), false)];
    let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
    assert!(apply(&p, &mut sched, false, false, &mut reached));
    assert_eq!(flags_of(p.lifetime()), 0, "it is no longer supported");
    assert_eq!(ids(&reached), vec![(sub(4), false), (sub(2), true), (sub(3), true), (sub(1), true)]);
    assert_eq!(
        [c.as_node(), m.as_node(), t.as_node()].map(|node: &dyn AnyNode| count(&node.lifetime().support_edges)),
        [0, 0, 0],
        "each lost the edge"
    );
    assert_eq!(flags_of(m.lifetime()), SUPPORTED, "the creation lost only the creator's hold");
    assert_eq!(crate::engine::lifetime::op::falls() - falls_before, 3, "and each was counted as a fall of its own");
    // A rise counts the same nodes back, and gives the creation the creator's hold again.
    reached.clear();
    counted(c.as_node(), 0, 0, 0, false, SUPPORTED);
    counted(m.as_node(), 0, 0, 0, false, SUPPORTED);
    counted(t.as_node(), 0, 0, 0, false, SUPPORTED);
    assert!(apply(&p, &mut sched, true, false, &mut reached));
    assert_eq!(flags_of(p.lifetime()), SUPPORTED);
    assert_eq!(ids(&reached), vec![(sub(2), false), (sub(3), false), (sub(1), false)]);
    assert_eq!(
        [c.as_node(), m.as_node(), t.as_node()].map(|node: &dyn AnyNode| count(&node.lifetime().support_edges)),
        [1, 1, 1]
    );
    assert_eq!(flags_of(m.lifetime()), SUPPORTED | BY_CREATOR);
    // Reaching only nodes already up leaves no mark; a creation already held is not counted twice.
    assert_eq!(flags_of(p.lifetime()) & INFLIGHT, 0, "nothing it reached is still down");
    assert!(!apply(&p, &mut sched, true, false, &mut reached), "nothing changed");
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
    for (marks, scoped, marked) in [
        (0, false, 0),
        (INFLIGHT, false, INFLIGHT),
        (INFLIGHT, true, 0),
        (CLAIMED, false, INFLIGHT),
        (CLAIMED, true, 0),
    ] {
        counted(p.as_node(), 0, 0, 0, false, 0);
        counted(c.as_node(), 0, 1, 0, scoped, SUPPORTED | marks);
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        assert!(apply(&p, &mut p.scheduling().lock(), true, false, &mut reached));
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
    let flagged: Arc<Trial> = Trial::fresh();
    flagged.flagged.store(true, Ordering::SeqCst);
    // The caller read no count and settles a fall, and by then an edge has been added; or a trial lets go of a node of its
    // loop, whose count tells nothing, and by then an increment has flagged it.
    for (edges, claim, falls) in [
        (1, None, false),
        (0, None, true),
        (1, Some(flagged.clone()), false),
        (0, Some(flagged), false),
        (1, Some(Trial::fresh()), true),
    ] {
        let trial: bool = claim.is_some();
        counted(p.as_node(), 0, edges, 0, false, SUPPORTED);
        counted(c.as_node(), 0, 1, 0, false, SUPPORTED);
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
        sched.claim = claim;
        apply(&p, &mut sched, false, false, &mut reached);
        sched.claim = None;
        assert_eq!(flags_of(p.lifetime()), if falls { 0 } else { SUPPORTED }, "{edges} edges, trial: {trial}");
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
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        let mut sched: SchedulingLockGuard<'_> = p.scheduling().lock();
        assert!(apply(&p, &mut sched, was_live, true, &mut reached));
        assert_eq!(flags_of(p.lifetime()) & INFLIGHT, 0, "was live: {was_live}");
        assert_eq!(count(&c.lifetime().blocking_parents), 1, "the child counts the block");
        assert!(reached.iter().all(|(_, fell): &(NodeRef, bool)| !fell), "and it is no fall");
    }
    p.scheduling().lock().subscribers.clear();
    before_p.restore(p.as_node());
    before_c.restore(c.as_node());
}
