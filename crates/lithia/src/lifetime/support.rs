// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support: what keeps top-level nodes alive without a handle, and the sweeps that let go of them.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use crate::graph::ids::NodeId;
use crate::graph::node::{ChangeSender, Header, NodeRef, Parents, SchedGuard, WeakNodeRef};
use crate::lifetime::op::Operation;
use crate::lifetime::sweep_lock::Held;

#[cfg(not(lithia_loom))]
static SWEEP: crate::sync::Padded<crate::lifetime::sweep_lock::SweepLock> =
    crate::sync::Padded(crate::lifetime::sweep_lock::SweepLock::new());
/// Set once any node is scoped; until then no node can be blocked by a scoped parent.
#[cfg(not(lithia_loom))]
static ANY_SCOPED: crate::sync::Padded<crate::sync::AtomicBool> =
    crate::sync::Padded(crate::sync::AtomicBool::new(false));
/// Set, under the sweep lock, once a node writes another; until then support flows only from older
/// nodes to newer ones, so a node support holds behind a starting point cannot owe it its support.
#[cfg(not(lithia_loom))]
static ANY_WRITER: crate::sync::Padded<crate::sync::AtomicBool> =
    crate::sync::Padded(crate::sync::AtomicBool::new(false));
/// Nodes support let go of that still live. A walk can hold something again only while there are some.
#[cfg(not(lithia_loom))]
static LET_GO: crate::sync::Padded<crate::sync::AtomicUsize> = crate::sync::Padded(crate::sync::AtomicUsize::new(0));
/// Sweeps under way; a rise from zero without the lock reads it after its count (spec §10.1).
#[cfg(not(lithia_loom))]
static SWEEPING: crate::sync::Padded<crate::sync::AtomicUsize> = crate::sync::Padded(crate::sync::AtomicUsize::new(0));
// Each loom execution starts from fresh statics, so models running side by side stay deterministic.
#[cfg(lithia_loom)]
loom::lazy_static! {
    static ref SWEEP: crate::sync::Mutex<()> = crate::sync::Mutex::new(());
    static ref ANY_SCOPED: crate::sync::AtomicBool = crate::sync::AtomicBool::new(false);
    static ref ANY_WRITER: crate::sync::AtomicBool = crate::sync::AtomicBool::new(false);
    static ref LET_GO: crate::sync::AtomicUsize = crate::sync::AtomicUsize::new(0);
    static ref SWEEPING: crate::sync::AtomicUsize = crate::sync::AtomicUsize::new(0);
}

/// Nodes an exact check of a starting point visits before it leaves the question to the walk.
const START_BUDGET: usize = 64;

// Ids of searches and walk steps, which a node's `Mark` names. They are unique and order nothing,
// and marks are read and written only under the sweep lock, which loom sees.
#[allow(clippy::disallowed_types)]
static MARKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A new search or walk step's id.
fn next_mark() -> u64 {
    MARKS.fetch_add(1, Ordering::Relaxed)
}

/// What one search under the sweep lock found of a node, in place of a map from ids (spec §10.1).
#[derive(Default)]
#[allow(clippy::disallowed_types)] // read and written only under the sweep lock
pub(crate) struct Mark {
    /// The search's id above eight bits of what it found.
    found: std::sync::atomic::AtomicU64,
    /// The last walk step that reached the node.
    visit: std::sync::atomic::AtomicU64,
}

/// In the region a sweep walked.
const REGION: u8 = 1;
const SUPPORTED: u8 = 2;
const UNSUPPORTED: u8 = 4;
const BLOCKED: u8 = 8;
const UNBLOCKED: u8 = 16;

impl Mark {
    /// What `search` found, or nothing if another search marked the node last.
    fn get(&self, search: u64) -> u8 {
        let word: u64 = self.found.load(Ordering::Relaxed);
        if word >> 8 == search { (word & 0xff) as u8 } else { 0 }
    }

    /// Adds `flags` to what `search` found.
    fn set(&self, search: u64, flags: u8) {
        let flags: u8 = self.get(search) | flags;
        self.found.store(search << 8 | u64::from(flags), Ordering::Relaxed);
    }

    /// Records that walk step `visit` reached the node; false if it had already.
    fn visit(&self, visit: u64) -> bool {
        self.visit.swap(visit, Ordering::Relaxed) != visit
    }
}

/// Set in an anchor count while the rise from zero that set it is not done (spec §10.1).
pub(crate) const RISING: usize = 1 << (usize::BITS - 1);

/// Whether a walk may find something to hold again.
fn any_let_go() -> bool {
    LET_GO.load(Ordering::SeqCst) != 0
}

/// Whether `header`'s node is an anchor: not a ghost, with an anchoring outside handle.
pub(crate) fn is_anchor(header: &Header) -> bool {
    !header.is_ghost() && header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0
}

/// Counts `count` more anchors on `node`. A count rises from zero without the sweep lock: either a
/// sweep that starts later reads it, or the rise reads `SWEEPING` after it and, with a sweep under way
/// or a node support let go of still alive, finishes under the lock, holding again what that node
/// reaches. Adding onto a rise not finished takes the lock too (spec §10.1).
pub(crate) fn add_anchors(header: &Header, count: usize, node: impl FnOnce() -> NodeRef) {
    let anchors: &crate::sync::AtomicUsize = &header.lifetime.anchors;
    let seen: usize = add_to_risen(anchors, count);
    if seen == usize::MAX {
        return;
    }
    if seen == 0 && anchors.compare_exchange(0, count | RISING, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        // Pairs with the sweep's fence: this rise reads the sweep's `SWEEPING`, or the sweep reads the count.
        crate::sync::fence(Ordering::SeqCst);
        if SWEEPING.load(Ordering::SeqCst) == 0 && !any_let_go() {
            anchors.fetch_and(!RISING, Ordering::SeqCst);
            return;
        }
        let mut keep: Vec<NodeRef> = Vec::new();
        let mut held: Vec<&'static crate::Site> = Vec::new();
        {
            let _lock: Held<'_> = Held::take(|| SWEEP.lock());
            if !header.is_ghost() && any_let_go() {
                rehold(node(), &mut keep, &mut held);
            }
            anchors.fetch_and(!RISING, Ordering::SeqCst);
        }
        release_walk(keep, held);
        return;
    }
    add_locked(header, count, node);
}

/// Counts `count` more anchors on `node` as a block's lease ends: a rise from zero always takes the
/// sweep lock (spec §10.1).
pub(crate) fn add_lease_anchors(header: &Header, count: usize, node: impl FnOnce() -> NodeRef) {
    if add_to_risen(&header.lifetime.anchors, count) != usize::MAX {
        add_locked(header, count, node);
    }
}

/// Adds `count` to a count that is not zero and not rising, and returns `usize::MAX`; otherwise adds
/// nothing and returns the count it saw.
fn add_to_risen(anchors: &crate::sync::AtomicUsize, count: usize) -> usize {
    let mut seen: usize = anchors.load(Ordering::SeqCst);
    while seen != 0 && seen & RISING == 0 {
        match anchors.compare_exchange_weak(seen, seen + count, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return usize::MAX,
            Err(now) => seen = now,
        }
    }
    seen
}

/// Adds under the sweep lock; from zero, or onto a rise not finished, it walks as that rise would.
fn add_locked(header: &Header, count: usize, node: impl FnOnce() -> NodeRef) {
    let mut keep: Vec<NodeRef> = Vec::new();
    let mut held: Vec<&'static crate::Site> = Vec::new();
    {
        let _lock: Held<'_> = Held::take(|| SWEEP.lock());
        let before: usize = header.lifetime.anchors.fetch_add(count, Ordering::SeqCst);
        if (before == 0 || before & RISING != 0) && !header.is_ghost() && any_let_go() {
            rehold(node(), &mut keep, &mut held);
        }
    }
    release_walk(keep, held);
}

/// Adds `node` to the writer lists of `targets` under the sweep lock; a supported writer then holds
/// again what support let go of downstream (spec §10.1).
pub(crate) fn add_writer(node: &NodeRef, targets: &[NodeRef]) {
    let mut keep: Vec<NodeRef> = Vec::new();
    let mut held: Vec<&'static crate::Site> = Vec::new();
    {
        let _lock: Held<'_> = Held::take(|| SWEEP.lock());
        // Before the edges exist, so no sweep sees an edge and trusts a node behind its start.
        if !targets.is_empty() {
            ANY_WRITER.store(true, Ordering::SeqCst);
        }
        for target in targets {
            target.header().lifetime.writers.lock().push(std::sync::Arc::downgrade(node));
        }
        if any_let_go() && !node.header().is_ghost() && Search::new(false, None).supported(node, &mut keep) {
            rehold(node.clone(), &mut keep, &mut held);
        }
    }
    release_walk(keep, held);
}

/// Under the sweep lock, holds again `from` and what support let go of downstream of it, stopping
/// at nodes support holds; a scoped node or one a scoped node blocks is not held.
fn rehold(from: NodeRef, keep: &mut Vec<NodeRef>, held: &mut Vec<&'static crate::Site>) {
    let mut search: Search = Search::new(false, None);
    let visit: u64 = next_mark();
    let start: NodeId = from.header().id;
    let mut stack: Vec<NodeRef> = vec![from];
    let mut next: Vec<NodeRef> = Vec::new();
    while let Some(current) = stack.pop() {
        let header: &Header = current.header();
        if !header.lifetime.mark.visit(visit) || header.is_ghost() {
            keep.push(current);
            continue;
        }
        // A node support holds holds what hangs off it already, unless a scoped node blocks that.
        let stop: bool =
            header.lifetime.scoped.load(Ordering::SeqCst) || is_held(header) || search.blocked(&current, keep);
        if !stop && header.lifetime.supportable {
            *header.lifetime.support.lock() = Some(current.clone());
            if header.lifetime.let_go.swap(false, Ordering::SeqCst) {
                let before: usize = LET_GO.fetch_sub(1, Ordering::SeqCst);
                debug_assert!(before > 0, "lithia: more let-go nodes held again than let go");
            }
            held.push(header.site);
        }
        if !stop || header.id == start {
            successors(&current, &mut next);
            stack.append(&mut next);
        }
        keep.push(current);
    }
}

/// Reports what a walk held again and drops its references, at the end of the operation if one is
/// under way, so never under a caller's lock.
fn release_walk(keep: Vec<NodeRef>, held: Vec<&'static crate::Site>) {
    for site in held {
        crate::diag::support_held(site);
    }
    if keep.is_empty() {
        return;
    }
    drop(crate::lifetime::op::keep_to_end(keep));
}

/// Forgets a freed node that support had let go of.
pub(crate) fn freed(header: &Header) {
    if header.lifetime.let_go.swap(false, Ordering::SeqCst) {
        let before: usize = LET_GO.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "lithia: more let-go nodes freed than let go");
    }
}

/// Whether support currently holds the node.
pub(crate) fn is_held(header: &Header) -> bool {
    header.lifetime.support.lock().is_some()
}

/// Records that `node`'s last anchor fell. While a parent of it is an anchor, support reaches it, and
/// since support flows only downstream nothing lost support through it: no sweep (spec §10.1).
pub(crate) fn raise_fallen(node: NodeRef) {
    // Pairs with the sweep's fence: a parent's sweep reads this node's fall, or this reads the parent's.
    crate::sync::fence(Ordering::SeqCst);
    // A scoped node, or a node below one without handles, may lose support whatever its parents do.
    if !ANY_SCOPED.load(Ordering::SeqCst) && has_anchored_parent(&node) {
        // What the sweep's check would have warned of: a memo support keeps running unread.
        check_unread(node.header());
        return;
    }
    raise(node);
}

/// Whether a parent of `node` is an anchor, read after `node`'s own count fell: a parent whose last
/// anchor falls meanwhile is raised, and its sweep walks through `node` and sees that fall.
fn has_anchored_parent(node: &NodeRef) -> bool {
    node.header()
        .parents
        .lock()
        .as_ref()
        .is_some_and(|parents: &Parents| parents.iter().any(|parent: &NodeRef| is_anchor(parent.header())))
}

/// Records that `node` may have lost support; sweeps at once unless an operation is under way.
pub(crate) fn raise(node: NodeRef) {
    if !needs_sweep(&node) {
        return;
    }
    if let Some(node) = crate::lifetime::op::raise(node) {
        // This thread is shutting down: sweep inline.
        drop(sweep(vec![node]));
    }
}

/// A node that support does not hold and that has no outgoing edges needs no sweep.
fn needs_sweep(node: &NodeRef) -> bool {
    let header: &Header = node.header();
    if is_held(header) || !header.targets.is_empty() {
        return true;
    }
    let guard: crate::graph::node::SchedGuard<'_> = header.lock_sched();
    guard.has_subscribers() || guard.holds_creations()
}

/// Lets go of every node held by support that no anchor reaches any more; returns the
/// references taken, for the caller to drop after the sweep lock is released.
pub(crate) fn sweep(starts: Vec<NodeRef>) -> Vec<NodeRef> {
    let mut keep: Vec<NodeRef> = Vec::new();
    let raised: usize = starts.len();
    let lock: Held<'_> = Held::take(|| SWEEP.lock());
    // Before any count is read: a rise without the lock sees this sweep, or this sweep sees the rise.
    SWEEPING.fetch_add(1, Ordering::SeqCst);
    crate::sync::fence(Ordering::SeqCst);
    // A starting point an anchor still reaches loses nothing downstream, since support flows
    // only forward. The check gives up after a few nodes; while no node writes another, it counts
    // a node support holds, other than the starting point, as supported: support then flows only
    // from older nodes to newer ones, so nothing behind the starting point lies downstream of it,
    // and a node it trusts wrongly lies in the region of the sweep that let it lose support (spec §10.1).
    let mut lost: Vec<NodeRef> = Vec::new();
    let mut still: Vec<NodeRef> = Vec::new();
    let mut exact: Search = Search::new(!ANY_WRITER.load(Ordering::SeqCst), Some(START_BUDGET));
    for node in starts {
        exact.restart(Some(START_BUDGET));
        if exact.supported(&node, &mut keep) {
            still.push(node);
        } else {
            lost.push(node);
        }
    }
    // The region: everything downstream of the starting points that lost support, up to
    // anchors. Outside it, a node support holds still counts as supported, since only nodes
    // downstream of a starting point can have lost support.
    let mut search: Search = Search::new(true, None);
    let mut order: Vec<NodeRef> = Vec::new();
    let mut stack: Vec<NodeRef> = lost;
    let mut next: Vec<NodeRef> = Vec::new();
    while let Some(node) = stack.pop() {
        if search.in_region(node.header()) {
            keep.push(node);
            continue;
        }
        search.mark(node.header(), REGION);
        successors(&node, &mut next);
        for after in next.drain(..) {
            if is_anchor(after.header()) || search.in_region(after.header()) {
                keep.push(after);
            } else {
                stack.push(after);
            }
        }
        order.push(node);
    }
    let walked: usize = order.len();
    // Counts every thread shares are changed once per sweep, or after the lock, never per node under it.
    let mut let_go: usize = 0;
    let mut sites: Vec<&'static crate::Site> = Vec::new();
    for node in &order {
        let header: &Header = node.header();
        if is_held(header)
            && !search.supported(node, &mut keep)
            && let Some(me) = header.lifetime.support.lock().take()
        {
            if !header.lifetime.let_go.swap(true, Ordering::SeqCst) {
                let_go += 1;
            }
            sites.push(header.site);
            keep.push(me);
        }
    }
    // Before the lock goes, so no node let go of here is freed before it counts.
    if let_go > 0 {
        LET_GO.fetch_add(let_go, Ordering::SeqCst);
    }
    let released: usize = sites.len();
    let unread: Vec<&'static crate::Site> =
        still.iter().chain(&order).filter_map(|node: &NodeRef| unread(node.header())).collect();
    keep.extend(still);
    keep.extend(order);
    SWEEPING.fetch_sub(1, Ordering::SeqCst);
    drop(lock);
    for site in sites {
        crate::diag::support_released(site);
    }
    for site in unread {
        crate::diag::unread_memo(site);
    }
    crate::diag::sweep(raised, walked, released);
    keep
}

/// Warns if support keeps the node running as a memo that nothing reads; for when it loses a reader.
pub(crate) fn check_unread(header: &Header) {
    if let Some(site) = unread(header) {
        crate::diag::unread_memo(site);
    }
}

/// The site of a memo that support keeps running though nothing reads it, for the warning.
fn unread(header: &Header) -> Option<&'static crate::Site> {
    if header.is_unit
        || !is_held(header)
        || !header.targets.is_empty()
        || header.lifetime.anchors.load(Ordering::SeqCst) > 0
        || header.lifetime.captured.load(Ordering::SeqCst) > 0
    {
        return None;
    }
    let readers: bool = header.changes.lock().as_ref().is_some_and(|sender: &ChangeSender| sender.receiver_count() > 0);
    (!readers && !header.lock_sched().has_subscribers()).then_some(header.site)
}

/// Appends the nodes support flows to from `node`: children, its generation, and the nodes it may write.
fn successors(node: &NodeRef, out: &mut Vec<NodeRef>) {
    let header: &Header = node.header();
    {
        let mut sched: SchedGuard<'_> = header.lock_sched();
        out.extend(sched.children());
        out.extend(sched.creations().cloned());
    }
    out.extend(header.targets.iter().filter_map(|weak: &WeakNodeRef| weak.upgrade()));
}

/// Appends the nodes support flows from into `node`: parents, writers, and the run that holds it.
fn predecessors(node: &NodeRef, out: &mut Vec<NodeRef>) {
    let header: &Header = node.header();
    // Under the parent list's own lock, never beside a scheduling lock.
    if let Some(parents) = header.parents.lock().as_ref() {
        out.extend(parents.iter().cloned());
    }
    header.lifetime.writers.lock().retain(|weak: &WeakNodeRef| match weak.upgrade() {
        Some(writer) => {
            out.push(writer);
            true
        }
        None => false,
    });
    if let Some(creator) = header.lifetime.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade) {
        out.push(creator);
    }
}

/// Backward reachability from anchors for one search under the sweep lock, remembered in the
/// nodes' marks; its work lists outlive each question, so a search allocates once.
struct Search {
    /// The id its marks carry.
    id: u64,
    /// Whether any node support holds outside the marked region counts as supported.
    trust: bool,
    /// Nodes left to visit; once spent, every answer is "unsupported".
    budget: Option<usize>,
    queue: VecDeque<NodeRef>,
    visited: Vec<usize>,
    before: Vec<NodeRef>,
    stack: Vec<NodeRef>,
    parents: Vec<NodeRef>,
}

impl Search {
    fn new(trust: bool, budget: Option<usize>) -> Search {
        Search {
            id: next_mark(),
            trust,
            budget,
            queue: VecDeque::new(),
            visited: Vec::new(),
            before: Vec::new(),
            stack: Vec::new(),
            parents: Vec::new(),
        }
    }

    /// Starts a new search with the same work lists, forgetting every answer.
    fn restart(&mut self, budget: Option<usize>) {
        self.id = next_mark();
        self.budget = budget;
    }

    fn flags(&self, header: &Header) -> u8 {
        header.lifetime.mark.get(self.id)
    }

    fn mark(&self, header: &Header, flags: u8) {
        header.lifetime.mark.set(self.id, flags);
    }

    fn in_region(&self, header: &Header) -> bool {
        self.flags(header) & REGION != 0
    }

    /// A node support holds outside the region, which this search may count as supported.
    fn trusted(&self, header: &Header) -> bool {
        self.trust && !self.in_region(header) && is_held(header)
    }

    /// Whether an anchor reaches `node` (the least fixpoint of support).
    fn supported(&mut self, node: &NodeRef, keep: &mut Vec<NodeRef>) -> bool {
        let start: &Header = node.header();
        let known: u8 = self.flags(start);
        if known & (SUPPORTED | UNSUPPORTED) != 0 {
            return known & SUPPORTED != 0;
        }
        let visit: u64 = next_mark();
        let mut queue: VecDeque<NodeRef> = std::mem::take(&mut self.queue);
        let mut visited: Vec<usize> = std::mem::take(&mut self.visited);
        let mut before: Vec<NodeRef> = std::mem::take(&mut self.before);
        queue.push_back(node.clone());
        let mut found: bool = false;
        while let Some(current) = queue.pop_front() {
            let header: &Header = current.header();
            if !header.lifetime.mark.visit(visit) {
                keep.push(current);
                continue;
            }
            let spent: bool = !self.spend();
            if !spent {
                if is_anchor(header) || (self.trusted(header) && header.id != start.id) {
                    found = true;
                } else if !header.lifetime.scoped.load(Ordering::SeqCst) && !self.blocked(&current, keep) {
                    predecessors(&current, &mut before);
                    for prior in before.drain(..) {
                        let flags: u8 = self.flags(prior.header());
                        if flags & SUPPORTED != 0 {
                            found = true;
                        }
                        if flags & (SUPPORTED | UNSUPPORTED) != 0 {
                            keep.push(prior);
                        } else {
                            queue.push_back(prior);
                        }
                    }
                }
            }
            visited.push(keep.len());
            keep.push(current);
            if spent || found {
                break;
            }
        }
        keep.extend(queue.drain(..));
        if found {
            self.mark(start, SUPPORTED);
        } else {
            for &index in &visited {
                self.mark(keep[index].header(), UNSUPPORTED);
            }
        }
        visited.clear();
        self.queue = queue;
        self.visited = visited;
        self.before = before;
        found
    }

    /// Takes one visit from the budget; false once it is spent.
    fn spend(&mut self) -> bool {
        match &mut self.budget {
            Some(0) => false,
            Some(left) => {
                *left -= 1;
                true
            }
            None => true,
        }
    }

    /// Whether `node` depends on a scoped node without handles, directly or through nodes without handles.
    fn blocked(&mut self, node: &NodeRef, keep: &mut Vec<NodeRef>) -> bool {
        if !ANY_SCOPED.load(Ordering::SeqCst) {
            return false;
        }
        let mut stack: Vec<NodeRef> = std::mem::take(&mut self.stack);
        let mut parents: Vec<NodeRef> = std::mem::take(&mut self.parents);
        stack.push(node.clone());
        let mut spent: bool = false;
        while let Some(top) = stack.pop() {
            if !self.spend() {
                // Spent: counting the node as blocked keeps the answer "unsupported".
                keep.push(top);
                spent = true;
                break;
            }
            let header: &Header = top.header();
            if self.flags(header) & (BLOCKED | UNBLOCKED) != 0 {
                keep.push(top);
                continue;
            }
            // A node support holds outside the region was decided unblocked, and only nodes
            // downstream of a starting point can have become blocked since, as with `supported`.
            if is_anchor(header) || self.trusted(header) {
                self.mark(header, UNBLOCKED);
                keep.push(top);
                continue;
            }
            let mut direct: bool = false;
            if let Some(list) = header.parents.lock().as_ref() {
                for parent in list {
                    let above: &Header = parent.header();
                    let flags: u8 = self.flags(above);
                    if (above.lifetime.scoped.load(Ordering::SeqCst) && !is_anchor(above)) || flags & BLOCKED != 0 {
                        direct = true;
                        break;
                    }
                    if flags & UNBLOCKED == 0 {
                        parents.push(parent.clone());
                    }
                }
            }
            if direct {
                self.mark(header, BLOCKED);
                keep.append(&mut parents);
                keep.push(top);
            } else if parents.is_empty() {
                self.mark(header, UNBLOCKED);
                keep.push(top);
            } else {
                stack.push(top);
                stack.append(&mut parents);
            }
        }
        keep.append(&mut stack);
        self.stack = stack;
        self.parents = parents;
        spent || self.flags(node.header()) & BLOCKED != 0
    }
}

/// Marks `node` scoped: support and its run's generation let go of it, and only its own
/// handles support it from now on (spec §10.2).
pub(crate) fn scope(node: &NodeRef) {
    let _op: Operation = crate::lifetime::op::enter();
    let header: &Header = node.header();
    ANY_SCOPED.store(true, Ordering::SeqCst);
    header.lifetime.scoped.store(true, Ordering::SeqCst);
    let me: Option<NodeRef> = header.lifetime.support.lock().take();
    if me.is_some() {
        crate::diag::support_released(header.site);
    }
    let creator: Option<NodeRef> = header.lifetime.held_by.lock().take().and_then(|weak: WeakNodeRef| weak.upgrade());
    let released: Option<NodeRef> =
        creator.as_ref().and_then(|creator: &NodeRef| creator.header().lock_sched().remove_creation(header.id));
    crate::lifetime::op::defer_resume(node);
    raise(node.clone());
    drop(released);
    drop(creator);
    drop(me);
}

/// Releases a run's generation: each member loses its creation edge and is a starting point.
pub(crate) fn release_generation(members: Vec<NodeRef>) {
    if members.is_empty() {
        return;
    }
    let _op: Operation = crate::lifetime::op::enter();
    for member in members {
        *member.header().lifetime.held_by.lock() = None;
        crate::lifetime::op::defer_resume(&member);
        raise(member);
    }
}
