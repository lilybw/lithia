// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::api::handle::SourceHandle;
use crate::api::options::{Options, Policies};
use crate::api::site::SupportHeldCounter;
use crate::engine::graph::header::Header;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::scheduling::SchedulingLockGuard;
use crate::engine::lifetime::op::Operation;
use crate::engine::lifetime::support::counts::{
    apply, count, crossing_up_pending, derive_support_flags, flags_lag_counts, flags_of, is_anchor, is_held,
    settle_now, settle_one, unread,
};
use crate::engine::lifetime::support::edges::{
    add_writer, count_creation_edge, count_parent_edge, creation_lost, lost_creator, writer_freed,
};
use crate::engine::lifetime::support::flags::{
    BLOCKS, BY_CREATOR, CLAIMED, DOWNSTREAM_OF_TARGET, DOWNSTREAM_OF_TARGET_DONE, INFLIGHT, LOOPED, LOST_CREATOR,
    SUPPORTED, UPSTREAM_OF_WRITER,
};
use crate::engine::lifetime::support::marks::{lift, lift_marks};
use crate::engine::lifetime::support::rise::{
    SEEN_INLINE, Seen, add_anchors, add_lease_anchors, flag_if_claimed, out_edges, wait_flagged,
};
use crate::engine::lifetime::support::trial::{ClaimResult, Member, Trial, claim, keep_reached, needs_trial, trials};
use crate::engine::lifetime::support::{OWED_FALL, OWED_SETTLE, RISING};
use crate::expand::options::DefaultComparator;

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
    fn of(header: &Header) -> Counts {
        Counts {
            flags: flags_of(header),
            edges: count(&header.lifetime.support_edges),
            blocked: count(&header.lifetime.blocking_parents),
            anchors: header.lifetime.anchors.load(Ordering::SeqCst),
        }
    }

    fn restore(&self, header: &Header) {
        header.lifetime.support_flags.store(self.flags, Ordering::SeqCst);
        header.lifetime.support_edges.store(self.edges as u64, Ordering::SeqCst);
        header.lifetime.blocking_parents.store(self.blocked as u64, Ordering::SeqCst);
        header.lifetime.anchors.store(self.anchors, Ordering::SeqCst);
    }
}

/// Puts `header`'s counts to `flags` and no edges.
fn reset(header: &Header, flags: u32) {
    header.lifetime.support_flags.store(flags, Ordering::SeqCst);
    header.lifetime.support_edges.store(0, Ordering::SeqCst);
    header.lifetime.blocking_parents.store(0, Ordering::SeqCst);
}

#[test]
fn a_new_edge_counts_what_its_parent_is_and_passes_on_its_marks() {
    let (parent, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (parent.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.header()), Counts::of(c.header()));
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
        reset(p.header(), parent_flags);
        reset(c.header(), 0);
        count_parent_edge(c.header(), p.header());
        let counted: (i64, i64, u32) = (
            count(&c.header().lifetime.support_edges),
            count(&c.header().lifetime.blocking_parents),
            flags_of(c.header()),
        );
        assert_eq!(counted, (edges, blocked, flags), "a parent marked {parent_flags}");
    }
    before_p.restore(p.header());
    before_c.restore(c.header());
}

#[test]
fn a_new_member_counts_what_its_creator_is_and_passes_on_its_marks() {
    let (creator, member): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (k, m): (NodeRef, NodeRef) = (creator.node.erased(), member.node.erased());
    let (before_k, before_m): (Counts, Counts) = (Counts::of(k.header()), Counts::of(m.header()));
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
        reset(k.header(), creator_flags);
        reset(m.header(), 0);
        count_creation_edge(m.header(), k.header());
        let counted: (i64, u32) = (count(&m.header().lifetime.support_edges), flags_of(m.header()));
        assert_eq!(counted, (edges, flags), "a creator marked {creator_flags}");
    }
    before_k.restore(k.header());
    before_m.restore(m.header());
}

#[test]
fn a_creation_its_creator_lets_go_of_takes_back_its_edge_once() {
    let member: SourceHandle<u32> = source();
    let m: NodeRef = member.node.erased();
    let before: Counts = Counts::of(m.header());
    let header: &Header = m.header();
    reset(header, BY_CREATOR);
    header.lifetime.support_edges.store(1, Ordering::SeqCst);
    creation_lost(header);
    assert_eq!((count(&header.lifetime.support_edges), flags_of(header)), (0, LOST_CREATOR));
    // With no creation edge counted, nothing is taken back.
    creation_lost(header);
    assert_eq!((count(&header.lifetime.support_edges), flags_of(header)), (0, LOST_CREATOR));
    reset(header, SUPPORTED);
    creation_lost(header);
    assert_eq!((count(&header.lifetime.support_edges), flags_of(header)), (0, SUPPORTED));
    before.restore(header);
}

#[test]
fn a_node_its_creator_let_go_of_settles_the_edge_it_lost_once() {
    let member: SourceHandle<u32> = source();
    let m: NodeRef = member.node.erased();
    let before: Counts = Counts::of(m.header());
    let header: &Header = m.header();
    let _op: Operation = crate::engine::lifetime::op::enter();
    // The flags it starts with, what it settles, the edges left of one, and what it counted.
    let cases: [(u32, bool, i64, u64); 4] = [
        (LOST_CREATOR, true, 1, 1),
        (BY_CREATOR, true, 0, 1),
        (LOST_CREATOR | BY_CREATOR, true, 0, 1),
        (0, false, 1, 0),
    ];
    for (flags, settles, edges, falls) in cases {
        reset(header, flags);
        header.lifetime.support_edges.store(1, Ordering::SeqCst);
        let falls_before: u64 = crate::engine::lifetime::op::falls();
        assert_eq!(lost_creator(header), settles, "flags {flags}");
        assert_eq!(count(&header.lifetime.support_edges), edges, "edges after {flags}");
        assert_eq!(flags_of(header) & (LOST_CREATOR | BY_CREATOR), 0, "flags after {flags}");
        assert_eq!(crate::engine::lifetime::op::falls() - falls_before, falls, "falls after {flags}");
    }
    before.restore(header);
}

#[test]
fn a_trial_notes_that_a_claimed_creator_let_go_of_creations() {
    let trial: Trial = Trial::new();
    assert!(!trial.creations_lost_since_walk.load(Ordering::SeqCst));
    trial.lost_edges();
    assert!(trial.creations_lost_since_walk.load(Ordering::SeqCst));
}

#[test]
fn a_new_writer_counts_an_edge_on_its_targets_only_while_it_is_supported() {
    let (writer, target): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (w, t): (NodeRef, NodeRef) = (writer.node.erased(), target.node.erased());
    let (before_w, before_t): (Counts, Counts) = (Counts::of(w.header()), Counts::of(t.header()));
    for (writer_flags, edges) in [(0, 0), (SUPPORTED, 1), (SUPPORTED | BLOCKS, 1), (BLOCKS, 0)] {
        reset(w.header(), writer_flags);
        reset(t.header(), 0);
        add_writer(&w, std::slice::from_ref(&t));
        assert_eq!(count(&t.header().lifetime.support_edges), edges, "a writer marked {writer_flags}");
        assert!(w.header().lock_scheduling().registered);
        *t.header().lifetime.writing_nodes.lock() = None;
    }
    before_w.restore(w.header());
    before_t.restore(t.header());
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
    let (before_w, before_t): (Counts, Counts) = (Counts::of(w.header()), Counts::of(t.header()));
    let _op: Operation = crate::engine::lifetime::op::enter();
    assert_eq!(count(&t.header().lifetime.support_edges), 1, "creation counted the edge");
    // Whether it registered, the flags it was freed with, and the edges its target is left with.
    for (registered, writer_flags, edges) in
        [(true, SUPPORTED, 0), (true, SUPPORTED | BLOCKS, 0), (false, SUPPORTED, 1), (true, 0, 1)]
    {
        reset(w.header(), writer_flags);
        t.header().lifetime.support_edges.store(1, Ordering::SeqCst);
        let falls_before: u64 = crate::engine::lifetime::op::falls();
        writer_freed(w.header(), registered);
        let fell: u64 = crate::engine::lifetime::op::falls() - falls_before;
        assert_eq!(
            (count(&t.header().lifetime.support_edges), fell),
            (edges, u64::from(edges == 0)),
            "{registered} {writer_flags}"
        );
        t.header().lifetime.support_flags.store(before_t.flags, Ordering::SeqCst);
    }
    before_w.restore(w.header());
    before_t.restore(t.header());
}

#[test]
fn support_holds_a_node_while_it_keeps_a_reference_to_it() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    assert!(!is_held(n.header()));
    *n.header().lifetime.support.lock() = Some(n.clone());
    assert!(is_held(n.header()));
    n.header().lifetime.support.lock().take();
    assert!(!is_held(n.header()));
}

/// A memo as `unread` finds it: held by support, with no anchor, capture, target or reader.
fn memo(node: &NodeRef) -> Counts {
    let before: Counts = Counts::of(node.header());
    node.header().lifetime.anchors.store(0, Ordering::SeqCst);
    *node.header().lifetime.support.lock() = Some(node.clone());
    before
}

fn unmemo(node: &NodeRef, before: &Counts) {
    node.header().lifetime.support.lock().take();
    node.header().lifetime.captured.store(0, Ordering::SeqCst);
    before.restore(node.header());
}

#[test]
fn a_memo_nothing_reads_is_found_only_if_support_alone_keeps_it() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = memo(&n);
    let header: &Header = n.header();
    assert_eq!(unread(&*n).map(|site: &crate::Site| site.line), Some(SITE.line), "kept by support alone");
    // An anchor or a rise under way that is not one, a capture, or a hold it lacks.
    header.lifetime.anchors.store(RISING, Ordering::SeqCst);
    assert!(unread(&*n).is_some(), "a rise not done anchors nothing yet");
    header.lifetime.anchors.store(1, Ordering::SeqCst);
    assert!(unread(&*n).is_none(), "an anchor");
    header.lifetime.anchors.store(0, Ordering::SeqCst);
    header.lifetime.captured.store(1, Ordering::SeqCst);
    assert!(unread(&*n).is_none(), "a capture");
    header.lifetime.captured.store(0, Ordering::SeqCst);
    header.lifetime.support.lock().take();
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
    let header: &Header = node.header();
    header.lock_scheduling().claim = None;
    *header.lifetime.trial.lock() = None;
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
        guard.header().lock_scheduling().claim = None;
    });
    let answer: ClaimResult = claim(node, trial);
    done.store(true, Ordering::SeqCst);
    releaser.join().unwrap();
    answer
}

/// Whether `claim` found `node` claimed by `other` and gave way to it.
fn gives_way_to(node: &NodeRef, trial: &Arc<Trial>, other: &Arc<Trial>) -> bool {
    node.header().lock_scheduling().claim = Some(other.clone());
    let answer: bool =
        matches!(claim_safely(node, trial), ClaimResult::YieldToOlder(held) if Arc::ptr_eq(&held, other));
    node.header().lock_scheduling().claim = None;
    answer
}

#[test]
fn a_trial_claims_a_supported_node_once_and_reads_its_counts_and_looped_out_edges() {
    let (target, other, writer): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (t, o, w): (NodeRef, NodeRef, NodeRef) = (target.node.erased(), other.node.erased(), writer.node.erased());
    let (before_t, before_o, before_w): (Counts, Counts, Counts) =
        (Counts::of(t.header()), Counts::of(o.header()), Counts::of(w.header()));
    let trial: Arc<Trial> = Arc::new(Trial::new());
    // Nothing supports it: nothing to claim.
    reset(t.header(), UPSTREAM_OF_WRITER);
    assert!(matches!(claim(&t, &trial), ClaimResult::NotEligible));
    assert!(t.header().lock_scheduling().claim.is_none() && flags_of(t.header()) & CLAIMED == 0);
    // Supported and not on a loop, it is claimed with its edge count; a second claim of it is a skip.
    reset(t.header(), SUPPORTED);
    t.header().lifetime.anchors.store(0, Ordering::SeqCst);
    t.header().lifetime.support_edges.store(3, Ordering::SeqCst);
    let ClaimResult::Claimed(member) = claim(&t, &trial) else { panic!("a supported node is claimed") };
    assert_eq!((member.anchored, member.edges, member.out.len()), (false, 3, 0));
    assert_eq!(flags_of(t.header()), SUPPORTED | CLAIMED);
    assert!(t.header().lock_scheduling().claim.as_ref().is_some_and(|held: &Arc<Trial>| Arc::ptr_eq(held, &trial)));
    assert!(matches!(claim_safely(&t, &trial), ClaimResult::NotEligible), "its own claim");
    unclaim(&t);

    // A node that writes looped nodes reaches them, unless an anchor keeps it anyway.
    let writer_of: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&o),
        crate::api::options::Policies::new(),
    );
    let x: NodeRef = writer_of.node.erased();
    let before_x: Counts = Counts::of(x.header());
    reset(o.header(), LOOPED);
    for (anchors, reaches) in [(0, 1), (1, 0)] {
        reset(x.header(), SUPPORTED);
        x.header().lifetime.anchors.store(anchors, Ordering::SeqCst);
        let ClaimResult::Claimed(member) = claim(&x, &trial) else { panic!("claimed") };
        assert_eq!((member.anchored, member.out.len()), (anchors > 0, reaches), "{anchors} anchors");
        unclaim(&x);
    }
    reset(o.header(), 0);
    reset(x.header(), SUPPORTED);
    x.header().lifetime.anchors.store(0, Ordering::SeqCst);
    let ClaimResult::Claimed(member) = claim(&x, &trial) else { panic!("claimed") };
    assert_eq!(member.out.len(), 0, "it reaches only looped nodes");
    unclaim(&x);

    // The nodes its runs created, that it counts an edge to, are reached; others are not.
    let (held, free): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (h, f): (NodeRef, NodeRef) = (held.node.erased(), free.node.erased());
    let (before_h, before_f): (Counts, Counts) = (Counts::of(h.header()), Counts::of(f.header()));
    reset(h.header(), LOOPED | BY_CREATOR);
    reset(f.header(), LOOPED);
    reset(w.header(), SUPPORTED);
    w.header().lifetime.anchors.store(0, Ordering::SeqCst);
    w.header().lock_scheduling().creations_mut().generation.extend([h.clone(), f.clone()]);
    let ClaimResult::Claimed(member) = claim(&w, &trial) else { panic!("claimed") };
    assert_eq!(member.out.iter().map(|n: &NodeRef| n.header().id).collect::<Vec<_>>(), vec![h.header().id]);
    unclaim(&w);
    w.header().lock_scheduling().creations_mut().generation.clear();
    before_h.restore(h.header());
    before_f.restore(f.header());

    before_x.restore(x.header());
    before_w.restore(w.header());
    before_o.restore(o.header());
    before_t.restore(t.header());
}

#[test]
fn a_trial_gives_way_to_an_older_one_that_holds_a_node() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let before: Counts = Counts::of(n.header());
    reset(n.header(), SUPPORTED);
    let (older, younger): (Arc<Trial>, Arc<Trial>) = (Arc::new(Trial::new()), Arc::new(Trial::new()));
    assert!(older.age < younger.age, "ages grow");
    assert!(gives_way_to(&n, &younger, &older));
    assert!(!gives_way_to(&n, &older, &younger), "an older trial waits for a younger one, which is not given way to");
    before.restore(n.header());
}

/// A candidate as `needs_trial` is asked about it: supported, on a loop, nothing outside counting it.
fn candidate(node: &NodeRef) -> Counts {
    let before: Counts = Counts::of(node.header());
    reset(node.header(), SUPPORTED | LOOPED);
    node.header().lifetime.anchors.store(0, Ordering::SeqCst);
    before
}

#[test]
fn a_candidate_needs_a_trial_only_while_the_loops_alone_count_it() {
    let (node, writer, creator): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (source(), source(), source());
    let (n, w, c): (NodeRef, NodeRef, NodeRef) = (node.node.erased(), writer.node.erased(), creator.node.erased());
    let (before_w, before_c): (Counts, Counts) = (Counts::of(w.header()), Counts::of(c.header()));
    let before: Counts = candidate(&n);
    assert!(needs_trial(&n));
    // Not supported, not on a loop, or one of the two alone, or an anchor.
    for flags in
        [0, SUPPORTED, LOOPED, SUPPORTED | DOWNSTREAM_OF_TARGET, SUPPORTED | UPSTREAM_OF_WRITER, LOOPED | BLOCKS]
    {
        reset(n.header(), flags);
        assert!(!needs_trial(&n), "flags {flags}");
    }
    reset(n.header(), SUPPORTED | LOOPED);
    n.header().lifetime.anchors.store(1, Ordering::SeqCst);
    assert!(!needs_trial(&n), "an anchor");
    n.header().lifetime.anchors.store(0, Ordering::SeqCst);
    assert!(needs_trial(&n));

    // A writer counts it from outside the loops unless it is supported on one, or is not supported.
    n.header().lifetime.writing_nodes.lock().get_or_insert_with(Box::default).push(Arc::downgrade(&w));
    for (flags, needs) in [
        (SUPPORTED, false),
        (SUPPORTED | DOWNSTREAM_OF_TARGET, false),
        (SUPPORTED | LOOPED, true),
        (LOOPED, true),
        (0, true),
    ] {
        reset(w.header(), flags);
        assert_eq!(needs_trial(&n), needs, "a writer marked {flags}");
    }
    *n.header().lifetime.writing_nodes.lock() = None;

    // So does the creator that holds it, if it counted an edge to it.
    let _: Option<WeakNodeRef> = n.header().hold_in(Some(Arc::downgrade(&c)));
    for (own, creator_flags, needs) in [
        (SUPPORTED | LOOPED | BY_CREATOR, SUPPORTED, false),
        (SUPPORTED | LOOPED | BY_CREATOR, SUPPORTED | LOOPED, true),
        (SUPPORTED | LOOPED | BY_CREATOR, 0, false),
        (SUPPORTED | LOOPED, SUPPORTED, true),
    ] {
        reset(n.header(), own);
        reset(c.header(), creator_flags);
        assert_eq!(needs_trial(&n), needs, "{own} held by {creator_flags}");
    }
    let _: Option<WeakNodeRef> = n.header().hold_in(None);
    before_c.restore(c.header());
    before_w.restore(w.header());
    before.restore(n.header());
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
        }
    };
    // a reaches b, b reaches c and a again; d reaches nothing and nothing reaches it.
    let members: Vec<Member> = vec![member(0, &[1]), member(1, &[2, 0]), member(2, &[]), member(3, &[])];
    let index: HashMap<NodeId, usize> =
        nodes.iter().enumerate().map(|(at, node): (usize, &NodeRef)| (node.header().id, at)).collect();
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
    let before: Vec<Counts> = all.iter().map(|node: &&NodeRef| Counts::of(node.header())).collect();
    for node in [&a1, &a2] {
        reset(node.header(), SUPPORTED | LOOPED);
        node.header().lifetime.anchors.store(0, Ordering::SeqCst);
    }
    for node in [&b1, &b2] {
        reset(node.header(), SUPPORTED | LOOPED);
        node.header().lifetime.anchors.store(0, Ordering::SeqCst);
        node.header().lifetime.support_edges.store(1, Ordering::SeqCst);
    }
    // Supported with nothing counting it, but on no loop: no trial may take it.
    reset(l.header(), SUPPORTED);
    l.header().lifetime.anchors.store(0, Ordering::SeqCst);
    trials(vec![a1.clone(), a2.clone(), l.clone()]);
    let live: Vec<bool> = all.iter().map(|node: &&NodeRef| flags_of(node.header()) & SUPPORTED != 0).collect();
    assert_eq!(live, vec![false, false, false, false, true], "both chains were let go, and the lone node was not");
    for (node, counts) in all.iter().zip(&before) {
        counts.restore(node.header());
    }
}

/// A node with `anchors` anchors, `edges` and `blocked` counts, scoped or not, and no flags.
fn counted(header: &Header, anchors: usize, edges: i64, blocked: i64, scoped: bool, flags: u32) {
    header.lifetime.anchors.store(anchors, Ordering::SeqCst);
    header.lifetime.support_edges.store(edges as u64, Ordering::SeqCst);
    header.lifetime.blocking_parents.store(blocked as u64, Ordering::SeqCst);
    header.lifetime.scoped.store(scoped, Ordering::SeqCst);
    header.lifetime.support_flags.store(flags, Ordering::SeqCst);
}

#[test]
fn support_reaches_a_node_an_anchor_or_an_unblocked_edge_holds_and_blocks_what_is_scoped_or_blocked() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
    let scoped_before: bool = header.lifetime.scoped.load(Ordering::SeqCst);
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
        counted(header, anchors, edges, blocked, scoped, 0);
        assert_eq!(
            derive_support_flags(header),
            expected,
            "{anchors} anchors, {edges} edges, {blocked} blocked, scoped {scoped}"
        );
        assert_eq!(is_anchor(header), anchors & !RISING > 0, "{anchors} anchors");
    }
    // Whether the flags lag the counts.
    counted(header, 0, 0, 0, false, 0);
    assert!(!flags_lag_counts(header));
    counted(header, 0, 0, 0, false, SUPPORTED);
    assert!(flags_lag_counts(header), "flagged live, counts say not");
    counted(header, 0, 1, 0, false, 0);
    assert!(flags_lag_counts(header), "counts say live, not flagged");
    counted(header, 0, 1, 0, false, SUPPORTED);
    assert!(!flags_lag_counts(header));
    counted(header, 0, 1, 0, true, 0);
    assert!(flags_lag_counts(header), "counts say blocks, not flagged");
    counted(header, 0, 1, 0, true, BLOCKS);
    assert!(!flags_lag_counts(header));
    counted(header, 0, 0, 0, false, BLOCKS);
    assert!(flags_lag_counts(header), "flagged blocks, counts say not");
    counted(header, 0, 0, 0, false, LOOPED | CLAIMED | BY_CREATOR);
    assert!(!flags_lag_counts(header), "other flags are no lag");
    before.restore(header);
    header.lifetime.scoped.store(scoped_before, Ordering::SeqCst);
}

#[test]
fn a_ghost_is_no_anchor_and_reached_by_no_support() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    counted(header, 1, 1, 0, false, 0);
    assert!(is_anchor(header) && derive_support_flags(header).0);
    header.transition(crate::engine::graph::header::phase::GHOST, crate::engine::graph::header::phase::PENDING);
    assert!(!is_anchor(header) && !derive_support_flags(header).0);
}

#[test]
fn a_rise_from_zero_marks_the_count_until_it_is_done() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
    header.lifetime.anchors.store(0, Ordering::SeqCst);
    let seen: std::cell::Cell<usize> = std::cell::Cell::new(0);
    add_anchors(header, 2, || {
        seen.set(header.lifetime.anchors.load(Ordering::SeqCst));
        n.clone()
    });
    assert!(RISING != 0 && seen.get() & RISING != 0, "the rise is under way while the node is brought in line");
    assert_eq!(seen.get() & !RISING, 2);
    assert_eq!(header.lifetime.anchors.load(Ordering::SeqCst), 2, "and done once it has");
    // Onto anchors already there, nothing rises.
    let called: std::cell::Cell<bool> = std::cell::Cell::new(false);
    add_anchors(header, 3, || {
        called.set(true);
        n.clone()
    });
    assert!(!called.get());
    assert_eq!(header.lifetime.anchors.load(Ordering::SeqCst), 5);
    before.restore(header);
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
        (Counts::of(t.header()), Counts::of(s.header()), Counts::of(w.header()));
    let scoped_before: bool = s.header().lifetime.scoped.load(Ordering::SeqCst);
    let ids = |nodes: &[NodeRef]| -> Vec<NodeId> { nodes.iter().map(|node: &NodeRef| node.header().id).collect() };
    s.header().lifetime.scoped.store(true, Ordering::SeqCst);
    let mut out: Vec<NodeRef> = Vec::new();
    out_edges(w.header(), &mut w.header().lock_scheduling(), &mut out);
    assert_eq!(ids(&out), vec![t.header().id], "a scoped target is not reached; a plain one is");
    // Nothing already in the list is looked at or dropped.
    let mut kept: Vec<NodeRef> = vec![s.clone()];
    out_edges(w.header(), &mut w.header().lock_scheduling(), &mut kept);
    assert_eq!(ids(&kept), vec![s.header().id, t.header().id]);
    s.header().lifetime.scoped.store(scoped_before, Ordering::SeqCst);
    before_w.restore(w.header());
    before_s.restore(s.header());
    before_t.restore(t.header());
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
    let (before_t, before_w): (Counts, Counts) = (Counts::of(t.header()), Counts::of(w.header()));
    // Not marked: nothing to lift.
    reset(w.header(), SUPPORTED);
    reset(t.header(), SUPPORTED);
    assert!(!lift(&w));
    // Marked, with what it reaches settled: the mark goes.
    reset(w.header(), SUPPORTED | INFLIGHT);
    assert!(lift(&w));
    assert_eq!(flags_of(w.header()), SUPPORTED);
    // Marked below too: it stays until that lifts.
    reset(w.header(), SUPPORTED | INFLIGHT);
    reset(t.header(), SUPPORTED | INFLIGHT);
    assert!(!lift(&w));
    assert_eq!(flags_of(w.header()), SUPPORTED | INFLIGHT);
    // What it reaches lags its counts: not lifted either.
    reset(t.header(), 0);
    t.header().lifetime.support_edges.store(1, Ordering::SeqCst);
    t.header().lifetime.anchors.store(0, Ordering::SeqCst);
    assert!(!lift(&w));
    // Not lagging, though not supported: lifted.
    t.header().lifetime.support_edges.store(0, Ordering::SeqCst);
    assert!(lift(&w));
    before_w.restore(w.header());
    before_t.restore(t.header());
}

#[test]
fn a_lease_ending_counts_its_anchors_like_any_other() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
    add_lease_anchors(header, 3, || n.clone());
    assert_eq!(header.lifetime.anchors.load(Ordering::SeqCst), before.anchors + 3);
    before.restore(header);
}

#[test]
fn a_node_lags_its_counts_only_while_unflagged_and_counted_live() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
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
        counted(header, anchors, edges, 0, false, flags);
        assert_eq!(crossing_up_pending(header), behind, "flags {flags}, {anchors} anchors, {edges} edges");
    }
    before.restore(header);
    header.lifetime.scoped.store(false, Ordering::SeqCst);
}

#[test]
fn settling_a_node_brings_its_flags_in_line_and_names_a_candidate_only_after_a_fall_on_a_loop() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
    let _op: Operation = crate::engine::lifetime::op::enter();
    // The counts say live, the flags do not: settling sets them.
    counted(header, 0, 1, 0, false, 0);
    settle_now(&n, false);
    assert_eq!(flags_of(header) & SUPPORTED, SUPPORTED);
    // Whether a fall left the node supported on a loop with nothing outside counting it.
    for (flags, anchors, fell, candidate) in [
        (SUPPORTED | LOOPED, 0, true, true),
        (SUPPORTED | LOOPED, 0, false, false),
        (SUPPORTED | LOOPED, 1, true, false),
        (SUPPORTED | DOWNSTREAM_OF_TARGET, 0, true, false),
        (SUPPORTED, 0, true, false),
    ] {
        counted(header, anchors, 1, 0, false, flags);
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        assert_eq!(settle_one(&n, fell, &mut reached), candidate, "flags {flags}, {anchors} anchors, fell {fell}");
    }
    before.restore(header);
    header.lifetime.scoped.store(false, Ordering::SeqCst);
}

#[test]
fn a_trial_a_node_is_flagged_by_is_waited_for_once_and_not_again() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
    assert!(!wait_flagged(), "nothing flagged");
    // Not claimed: nothing to flag.
    reset(header, SUPPORTED);
    assert!(!flag_if_claimed(header));
    // Claimed by a trial the node holds no record of: nothing to flag either.
    reset(header, SUPPORTED | CLAIMED);
    *header.lifetime.trial.lock() = None;
    assert!(!flag_if_claimed(header));
    assert!(!wait_flagged());
    // Claimed by a trial: it is flagged, and a rise waits until it has carried the increment out.
    let trial: Arc<Trial> = Trial::fresh();
    *header.lifetime.trial.lock() = Some(trial.clone());
    // A record of a trial that has let go of its claim is no claim.
    reset(header, SUPPORTED);
    assert!(!flag_if_claimed(header) && !trial.flagged.load(Ordering::SeqCst) && !wait_flagged());
    reset(header, CLAIMED);
    assert!(flag_if_claimed(header));
    trial.carried_out.store(true, Ordering::SeqCst);
    assert!(wait_flagged());
    trial.flagged.store(false, Ordering::SeqCst);
    trial.carried_out.store(false, Ordering::SeqCst);
    reset(header, SUPPORTED | CLAIMED);
    assert!(flag_if_claimed(header));
    assert!(trial.flagged.load(Ordering::SeqCst));
    trial.carried_out.store(true, Ordering::SeqCst);
    assert!(wait_flagged());
    assert!(!wait_flagged(), "each flag is waited for once");
    *header.lifetime.trial.lock() = None;
    before.restore(header);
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
        (Counts::of(t.header()), Counts::of(w.header()), Counts::of(o.header()));
    // The writer's mark waited for the target's; `o` is marked and written by nobody.
    reset(w.header(), INFLIGHT);
    reset(t.header(), SUPPORTED | INFLIGHT);
    reset(o.header(), SUPPORTED | INFLIGHT);
    lift_marks(vec![Arc::downgrade(&t)]);
    assert_eq!(flags_of(t.header()), SUPPORTED, "the mark goes");
    assert_eq!(flags_of(w.header()), 0, "and the one that waited for it");
    assert_eq!(flags_of(o.header()), SUPPORTED | INFLIGHT, "no other");
    // A mark that cannot lift yet stays, and holds back those above it.
    let below: SourceHandle<u32> = crate::expand::create::node_with_body_and_no_code(
        &SITE,
        std::slice::from_ref(&t),
        crate::api::options::Policies::new(),
    );
    let b: NodeRef = below.node.erased();
    let before_b: Counts = Counts::of(b.header());
    reset(w.header(), SUPPORTED | INFLIGHT);
    reset(t.header(), SUPPORTED | INFLIGHT);
    reset(b.header(), INFLIGHT);
    lift_marks(vec![Arc::downgrade(&b)]);
    assert_eq!(flags_of(b.header()), INFLIGHT, "what it reaches is marked still");
    assert_eq!(flags_of(t.header()), SUPPORTED | INFLIGHT);
    before_b.restore(b.header());
    before_o.restore(o.header());
    before_w.restore(w.header());
    before_t.restore(t.header());
}

#[test]
fn a_claimed_node_leaves_its_settling_and_its_fall_to_its_trial() {
    let node: SourceHandle<u32> = source();
    let n: NodeRef = node.node.erased();
    let header: &Header = n.header();
    let before: Counts = Counts::of(header);
    for (fell, owed) in [(false, OWED_SETTLE), (true, OWED_SETTLE | OWED_FALL)] {
        header.lock_scheduling().claim = Some(Trial::fresh());
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        assert!(!settle_one(&n, fell, &mut reached), "a claimed node names no candidate");
        let mut sched: SchedulingLockGuard<'_> = header.lock_scheduling();
        assert_eq!(sched.owed_to_trial, owed, "a fall of {fell}");
        assert!(reached.is_empty(), "and settles nothing now");
        sched.owed_to_trial = 0;
        sched.claim = None;
    }
    before.restore(header);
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
    let before: Vec<Counts> = all.iter().map(|node: &&NodeRef| Counts::of(node.header())).collect();
    let registered: bool = p.header().lock_scheduling().registered;
    {
        let mut sched: SchedulingLockGuard<'_> = p.header().lock_scheduling();
        sched.registered = true;
        sched.subscribers.insert(c.header().id, crate::access::sub_nodes::SubNode::NODE, Arc::downgrade(&c));
        sched.creations_mut().generation.push(m.clone());
    }
    let ids = |reached: &[(NodeRef, bool)]| -> Vec<(NodeId, bool)> {
        reached.iter().map(|(node, fell): &(NodeRef, bool)| (node.header().id, *fell)).collect()
    };
    let sub = |id: usize| -> NodeId { all[id].header().id };
    let falls_before: u64 = crate::engine::lifetime::op::falls();
    // A fall with one entry already reached: the child, the creation and the target lose an edge.
    reset(p.header(), SUPPORTED);
    reset(c.header(), SUPPORTED);
    counted(c.header(), 0, 1, 0, false, SUPPORTED);
    counted(m.header(), 0, 1, 0, false, SUPPORTED | BY_CREATOR);
    counted(t.header(), 0, 1, 0, false, SUPPORTED);
    let mut reached: Vec<(NodeRef, bool)> = vec![(o.clone(), false)];
    let mut sched: SchedulingLockGuard<'_> = p.header().lock_scheduling();
    assert!(apply(&p, &mut sched, false, false, &mut reached));
    assert_eq!(flags_of(p.header()), 0, "it is no longer supported");
    assert_eq!(ids(&reached), vec![(sub(4), false), (sub(2), true), (sub(3), true), (sub(1), true)]);
    assert_eq!(
        [c.header(), m.header(), t.header()].map(|header: &Header| count(&header.lifetime.support_edges)),
        [0, 0, 0],
        "each lost the edge"
    );
    assert_eq!(flags_of(m.header()), SUPPORTED, "the creation lost only the creator's hold");
    assert_eq!(crate::engine::lifetime::op::falls() - falls_before, 3, "and each was counted as a fall of its own");
    // A rise counts the same nodes back, and gives the creation the creator's hold again.
    reached.clear();
    counted(c.header(), 0, 0, 0, false, SUPPORTED);
    counted(m.header(), 0, 0, 0, false, SUPPORTED);
    counted(t.header(), 0, 0, 0, false, SUPPORTED);
    assert!(apply(&p, &mut sched, true, false, &mut reached));
    assert_eq!(flags_of(p.header()), SUPPORTED);
    assert_eq!(ids(&reached), vec![(sub(2), false), (sub(3), false), (sub(1), false)]);
    assert_eq!(
        [c.header(), m.header(), t.header()].map(|header: &Header| count(&header.lifetime.support_edges)),
        [1, 1, 1]
    );
    assert_eq!(flags_of(m.header()), SUPPORTED | BY_CREATOR);
    // Reaching only nodes already up leaves no mark; a creation already held is not counted twice.
    assert_eq!(flags_of(p.header()) & INFLIGHT, 0, "nothing it reached is still down");
    assert!(!apply(&p, &mut sched, true, false, &mut reached), "nothing changed");
    sched.registered = registered;
    sched.creations_mut().generation.clear();
    sched.subscribers.clear();
    drop(sched);
    for (node, counts) in all.iter().zip(&before) {
        counts.restore(node.header());
    }
    drop(writer);
}

#[test]
fn a_node_that_blocks_or_unblocks_alone_is_never_marked_for_what_it_reaches() {
    let (node, child): (SourceHandle<u32>, SourceHandle<u32>) = (source(), source());
    let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
    let (before_p, before_c): (Counts, Counts) = (Counts::of(p.header()), Counts::of(c.header()));
    {
        let mut sched: SchedulingLockGuard<'_> = p.header().lock_scheduling();
        sched.subscribers.insert(c.header().id, crate::access::sub_nodes::SubNode::NODE, Arc::downgrade(&c));
    }
    // The child is down and not scoped: a rise would mark the node, a change of blocking does not.
    for was_live in [false, true] {
        counted(p.header(), 0, 0, 0, false, if was_live { SUPPORTED } else { 0 });
        counted(c.header(), 0, 0, 0, false, 0);
        let mut reached: Vec<(NodeRef, bool)> = Vec::new();
        let mut sched: SchedulingLockGuard<'_> = p.header().lock_scheduling();
        assert!(apply(&p, &mut sched, was_live, true, &mut reached));
        assert_eq!(flags_of(p.header()) & INFLIGHT, 0, "was live: {was_live}");
        assert_eq!(count(&c.header().lifetime.blocking_parents), 1, "the child counts the block");
        assert!(reached.iter().all(|(_, fell): &(NodeRef, bool)| !fell), "and it is no fall");
    }
    p.header().lock_scheduling().subscribers.clear();
    before_p.restore(p.header());
    before_c.restore(c.header());
}
