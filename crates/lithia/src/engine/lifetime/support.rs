// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Support: what keeps top-level nodes alive without a handle. Each node counts the support edges into
//! it from supported nodes; a loop that lost its last anchor is let go by a local trial deletion (spec §10.1).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{ChangeSender, Header, LetGo, NodeRef, Parents, SchedGuard, WeakNodeRef};
use crate::engine::lifetime::op::Operation;
use crate::engine::sync::{AtomicBool, AtomicU64, Mutex};

/// Bits of a node's `flags` word. `LIVE`, `BLOCKS` and a member's `BY_CREATOR` change only under the
/// scheduling lock of the node whose edges they count; the marks are set once and never cleared.
pub(crate) mod flags {
    /// Supported: an anchor reaches it (spec §10.1).
    pub(crate) const LIVE: u32 = 1;
    /// It blocks its children: scoped or blocked, with no outside handle (spec §10.2).
    pub(crate) const BLOCKS: u32 = 2;
    /// Its creator holds it and is supported, which its edge count includes.
    pub(crate) const BY_CREATOR: u32 = 4;
    /// Downstream, by parent and creation edges, of a node a body may write.
    pub(crate) const ABOVE: u32 = 8;
    /// `ABOVE` has reached everything downstream of the node.
    pub(crate) const ABOVE_DONE: u32 = 16;
    /// Upstream, by parent and creation edges, of a body that may write.
    pub(crate) const BELOW: u32 = 32;
    /// `BELOW` has reached everything upstream of the node.
    pub(crate) const BELOW_DONE: u32 = 64;
    /// A trial has claimed it: an increment flags the trial instead of crossing it.
    pub(crate) const CLAIMED: u32 = 128;
    /// Its creator let go of it and took back its edge under the creator's lock; it has yet to settle.
    pub(crate) const LOST_CREATOR: u32 = 256;
    /// A crossing up of it left a node its edges reach behind: a cascade may be in flight below it.
    pub(crate) const INFLIGHT: u32 = 512;
    /// Both marks: only such a node can lie on a support loop.
    pub(crate) const LOOPED: u32 = ABOVE | BELOW;
}
use flags::{ABOVE, ABOVE_DONE, BELOW, BELOW_DONE, BLOCKS, BY_CREATOR, CLAIMED, INFLIGHT, LIVE, LOOPED, LOST_CREATOR};

/// Set in an anchor count while the rise from zero that set it is not done: an add onto it waits.
pub(crate) const RISING: usize = 1 << (usize::BITS - 1);

crate::engine::sync::thread_local! {
    /// Trials this thread's increments flagged since its rise began; the rise waits for their carry-out.
    static FLAGGED: RefCell<Vec<Arc<Trial>>> = const { RefCell::new(Vec::new()) };
}

/// A claimed node's settling waited for its trial.
pub(crate) const OWED_SETTLE: u8 = 1;
/// A support count of a claimed node fell meanwhile.
pub(crate) const OWED_FALL: u8 = 2;

/// A signed count kept in an atomic word; a decrement may land before the increment it undoes.
fn count(cell: &AtomicU64) -> i64 {
    cell.load(Ordering::SeqCst) as i64
}

fn add(cell: &AtomicU64, delta: i64) {
    cell.fetch_add(delta as u64, Ordering::SeqCst);
}

fn flags_of(header: &Header) -> u32 {
    header.lifetime.flags.load(Ordering::SeqCst)
}

/// Whether `header`'s node is an anchor: not a ghost, with an anchoring outside handle.
pub(crate) fn is_anchor(header: &Header) -> bool {
    !header.is_ghost() && header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0
}

/// Whether the node may lie on a support loop.
fn looped(header: &Header) -> bool {
    flags_of(header) & LOOPED == LOOPED
}

/// Whether support reaches the node, and whether it blocks its children, from its counts now; the
/// fence makes one of two threads that each change a count and then derive see both changes.
fn derive(header: &Header) -> (bool, bool) {
    crate::engine::sync::fence(Ordering::SeqCst);
    derive_now(header)
}

/// `derive` for a caller that has fenced already.
fn derive_now(header: &Header) -> (bool, bool) {
    let ghost: bool = header.is_ghost();
    let anchored: bool = !ghost && header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0;
    let scoped: bool = header.lifetime.scoped.load(Ordering::SeqCst);
    let blocked: bool = count(&header.lifetime.blocked) > 0;
    let live: bool = !ghost && (anchored || (!scoped && !blocked && count(&header.lifetime.edges) > 0));
    (live, !anchored && (scoped || blocked))
}

/// Whether the node's flags lag its counts, read after the change that asks.
fn stale(header: &Header) -> bool {
    crate::engine::sync::fence(Ordering::SeqCst);
    let flags: u32 = flags_of(header);
    let (live, blocks): (bool, bool) = derive_now(header);
    live != (flags & LIVE != 0) || blocks != (flags & BLOCKS != 0)
}

/// Counts `count` more anchors on `node`. A rise from zero is done, and the handle the caller's, once
/// it has brought the node and what lags below it in line; an add onto a rise not done waits for it (spec §10.1).
pub(crate) fn add_anchors(header: &Header, count: usize, node: impl FnOnce() -> NodeRef) {
    let anchors: &crate::engine::sync::AtomicUsize = &header.lifetime.anchors;
    let mut seen: usize = anchors.load(Ordering::SeqCst);
    loop {
        if seen == 0 {
            match anchors.compare_exchange(0, count | RISING, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => {
                    rise(&[node()]);
                    anchors.fetch_and(!RISING, Ordering::SeqCst);
                    return;
                }
                Err(now) => seen = now,
            }
            continue;
        }
        match anchors.compare_exchange_weak(seen, seen + count, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => {
                while seen & RISING != 0 {
                    crate::engine::sync::yield_now();
                    seen = anchors.load(Ordering::SeqCst);
                }
                return;
            }
            Err(now) => seen = now,
        }
    }
}

/// The rise side: brings each raised node in line, waits for the trials its increments flagged, then
/// walks down through supported nodes crossing each lagging one, until a walk finds none (spec §10.1).
fn rise(raised: &[NodeRef]) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    let _ = FLAGGED.try_with(|flagged: &RefCell<Vec<Arc<Trial>>>| flagged.borrow_mut().clear());
    // Pairs the increments with the claims a trial reads counts after.
    crate::engine::sync::fence(Ordering::SeqCst);
    for node in raised {
        flag_if_claimed(node.header());
        settle_now(node, false);
    }
    wait_flagged();
    let walked: usize = rise_walk(raised);
    crate::engine::lifetime::op::count_rise(walked);
}

/// Nodes a rise's walk keeps inline before it spills into an ordered set.
const SEEN_INLINE: usize = 32;

/// The nodes a walk has visited: a list it scans while short, an ordered set past `SEEN_INLINE`.
#[derive(Default)]
struct Seen {
    few: smallvec::SmallVec<[NodeId; SEEN_INLINE]>,
    many: Option<BTreeSet<NodeId>>,
}

impl Seen {
    /// Records `id`; false if the walk visited it already.
    fn insert(&mut self, id: NodeId) -> bool {
        if let Some(many) = self.many.as_mut() {
            return many.insert(id);
        }
        if self.few.contains(&id) {
            return false;
        }
        if self.few.len() < SEEN_INLINE {
            self.few.push(id);
        } else {
            let mut many: BTreeSet<NodeId> = self.few.drain(..).collect();
            many.insert(id);
            self.many = Some(many);
        }
        true
    }
}

/// Walks from `raised`, crossing each lagging node it meets that no trial has claimed, and below a node only
/// while it is supported and marked; again until a pass crosses nothing and flags no trial (spec §10.1).
fn rise_walk(raised: &[NodeRef]) -> usize {
    let mut walked: usize = 0;
    let mut next: Vec<NodeRef> = Vec::new();
    loop {
        let mut seen: Seen = Seen::default();
        let mut stack: Vec<NodeRef> = raised.to_vec();
        let mut marked: Vec<NodeRef> = Vec::new();
        let mut crossed: bool = false;
        while let Some(node) = stack.pop() {
            let header: &Header = node.header();
            if !seen.insert(header.id) {
                continue;
            }
            walked += 1;
            if flags_of(header) & (LIVE | CLAIMED) == 0 && lagging(header) {
                settle_now(&node, false);
                crossed = true;
            }
            // Only a crossing up that left a node behind marks its node: elsewhere nothing below lags.
            if flags_of(header) & (LIVE | INFLIGHT) != LIVE | INFLIGHT {
                continue;
            }
            {
                let mut sched: SchedGuard<'_> = header.lock_sched();
                out_edges(header, &mut sched, &mut next);
            }
            stack.append(&mut next);
            marked.push(node);
        }
        let flagged: bool = wait_flagged();
        if !crossed && !flagged {
            // Any thread may lift a mark once nothing below it lags or is marked: the lowest first.
            for node in marked.iter().rev() {
                lift(node);
            }
            return walked;
        }
    }
}

/// Appends the nodes `header`'s edges reach that support can reach through them, so not scoped ones;
/// under its scheduling lock.
fn out_edges(header: &Header, sched: &mut SchedGuard<'_>, out: &mut Vec<NodeRef>) {
    let from: usize = out.len();
    out.extend(sched.children());
    out.extend(sched.creations().cloned());
    if sched.registered {
        out.extend(header.targets.iter().filter_map(WeakNodeRef::upgrade));
    }
    let mut at: usize = from;
    while at < out.len() {
        if out[at].header().lifetime.scoped.load(Ordering::SeqCst) {
            out.swap_remove(at);
        } else {
            at += 1;
        }
    }
}

/// Lifts `node`'s mark if nothing its edges reach lags or is marked, under its scheduling lock, so no
/// crossing of it marks it again meanwhile; true if it lifted it (spec §10.1).
fn lift(node: &NodeRef) -> bool {
    let header: &Header = node.header();
    if flags_of(header) & INFLIGHT == 0 {
        return false;
    }
    let mut out: Vec<NodeRef> = Vec::new();
    let settled: bool = {
        let mut sched: SchedGuard<'_> = header.lock_sched();
        out_edges(header, &mut sched, &mut out);
        crate::engine::sync::fence(Ordering::SeqCst);
        let settled: bool = out.iter().all(|after: &NodeRef| {
            let below: &Header = after.header();
            flags_of(below) & INFLIGHT == 0 && !(flags_of(below) & LIVE == 0 && derive_now(below).0)
        });
        if settled {
            header.lifetime.flags.fetch_and(!INFLIGHT, Ordering::SeqCst);
        }
        settled
    };
    // Dropped once the lock is released.
    drop(out);
    settled
}

/// Lifts the marks this thread's crossings set, once its cascades are done, the last set first; a lift
/// looks again at the marked nodes with edges into the node, whose marks waited for it (spec §10.1).
pub(crate) fn lift_marks(marked: Vec<WeakNodeRef>) {
    let mut stack: Vec<NodeRef> = marked.iter().filter_map(WeakNodeRef::upgrade).collect();
    while let Some(node) = stack.pop() {
        if !lift(&node) {
            continue;
        }
        let header: &Header = node.header();
        let mut above: Vec<NodeRef> = Vec::new();
        if let Some(parents) = header.parents.lock().as_ref() {
            above.extend(parents.iter().cloned());
        }
        if let Some(creator) = header.lifetime.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade) {
            above.push(creator);
        }
        above.extend(header.lifetime.writers.lock().iter().filter_map(WeakNodeRef::upgrade));
        stack.extend(above.into_iter().filter(|up: &NodeRef| flags_of(up.header()) & INFLIGHT != 0));
    }
}

/// Whether the node's state is behind its count: a crossing up counted and not made yet.
fn lagging(header: &Header) -> bool {
    crate::engine::sync::fence(Ordering::SeqCst);
    flags_of(header) & LIVE == 0 && derive_now(header).0
}

/// Settles `node` on this thread now; what that reaches is settled in its operation.
fn settle_now(node: &NodeRef, fell: bool) {
    let mut reached: Vec<(NodeRef, bool)> = Vec::new();
    let candidate: bool = settle_one(node, fell, &mut reached);
    for (after, fell) in reached {
        settle_later(after, fell);
    }
    if candidate {
        crate::engine::lifetime::op::note_candidate(node.clone());
    }
}

/// After an increment and a fence: if a trial has claimed the node, flags the trial, which then lets go of
/// nothing more and carries the increment out; a rise waits for that. True if it flagged one.
fn flag_if_claimed(header: &Header) -> bool {
    if flags_of(header) & CLAIMED == 0 {
        return false;
    }
    let trial: Option<Arc<Trial>> = header.lifetime.trial.lock().clone();
    let Some(trial) = trial else {
        return false;
    };
    trial.flagged.store(true, Ordering::SeqCst);
    let _ = FLAGGED.try_with(|flagged: &RefCell<Vec<Arc<Trial>>>| flagged.borrow_mut().push(trial));
    true
}

/// Waits until every trial this thread flagged has carried out its increments; true if there was one.
fn wait_flagged() -> bool {
    let flagged: Vec<Arc<Trial>> = FLAGGED
        .try_with(|flagged: &RefCell<Vec<Arc<Trial>>>| std::mem::take(&mut *flagged.borrow_mut()))
        .unwrap_or_default();
    for trial in &flagged {
        while !trial.carried.load(Ordering::SeqCst) {
            crate::engine::sync::yield_now();
        }
    }
    !flagged.is_empty()
}

/// Counts `count` more anchors on `node` as a block's lease ends.
pub(crate) fn add_lease_anchors(header: &Header, count: usize, node: impl FnOnce() -> NodeRef) {
    add_anchors(header, count, node);
}

/// Records that `node`'s last anchor fell. A node that stays supported and lies on no loop needs
/// nothing more; one on a loop may now be held only by the loop, so it is settled (spec §10.1).
pub(crate) fn raise_fallen(node: NodeRef) {
    crate::engine::lifetime::op::count_falls(1);
    let header: &Header = node.header();
    if !stale(header) && !looped(header) {
        // A fall that changes nothing still warns of a memo support keeps running unread.
        check_unread(header);
        return;
    }
    settle_later(node, true);
}

/// Settles `node` in this thread's operation, or here while the thread shuts down.
pub(crate) fn settle_later(node: NodeRef, fell: bool) {
    if let Some((node, fell)) = crate::engine::lifetime::op::settle_later(node, fell) {
        let mut stack: Vec<(NodeRef, bool)> = vec![(node, fell)];
        let mut candidates: Vec<NodeRef> = Vec::new();
        while let Some((node, fell)) = stack.pop() {
            if settle_one(&node, fell, &mut stack) {
                candidates.push(node);
            }
        }
        if !candidates.is_empty() {
            trials(candidates);
        }
    }
}

/// Brings `node`'s flags in line with its counts, appending the nodes whose counts that changed;
/// true if a fall left it supported on a possible loop with nothing outside every loop counting it.
pub(crate) fn settle_one(node: &NodeRef, fell: bool, reached: &mut Vec<(NodeRef, bool)>) -> bool {
    let header: &Header = node.header();
    let mut change: Change = Change::default();
    {
        let mut sched: SchedGuard<'_> = header.lock_sched();
        if sched.claim.is_some() {
            // Its trial settles it when it lets go of its claim.
            sched.owed |= OWED_SETTLE | if fell { OWED_FALL } else { 0 };
            return false;
        }
        loop {
            let (live, blocks): (bool, bool) = derive(header);
            if !apply(node, &mut sched, live, blocks, reached) {
                break;
            }
        }
        hold(node, &mut change);
    }
    change.finish(header);
    fell && flags_of(header) & (LIVE | LOOPED) == LIVE | LOOPED && !is_anchor(header)
}

/// What settling changed of a node's self-reference, reported once its lock is released.
#[derive(Default)]
struct Change {
    held: bool,
    released: Option<NodeRef>,
}

impl Change {
    fn finish(self, header: &Header) {
        if self.held {
            crate::engine::diag::support_held(header.site);
        }
        if let Some(me) = self.released {
            crate::engine::diag::support_released(header.site);
            drop(crate::engine::lifetime::op::keep_to_end(vec![me]));
        }
    }
}

/// Takes or drops support's self-reference to match the node's flags; under its scheduling lock.
fn hold(node: &NodeRef, change: &mut Change) {
    let header: &Header = node.header();
    if !header.lifetime.supportable {
        return;
    }
    let want: bool = flags_of(header) & LIVE != 0 && !header.lifetime.scoped.load(Ordering::SeqCst);
    let mut slot: crate::engine::sync::MutexGuard<'_, Option<NodeRef>> = header.lifetime.support.lock();
    if want && slot.is_none() && !header.is_ghost() {
        *slot = Some(node.clone());
        change.held = true;
    } else if !want && slot.is_some() {
        change.released = slot.take();
    }
}

/// Sets the node's flags to `live` and `blocks`, counting the change on every node its edges reach;
/// false if they were so already. Under its scheduling lock, so a new edge reads the flags as they are.
fn apply(
    node: &NodeRef,
    sched: &mut SchedGuard<'_>,
    live: bool,
    blocks: bool,
    reached: &mut Vec<(NodeRef, bool)>,
) -> bool {
    let header: &Header = node.header();
    let flags: u32 = flags_of(header);
    let (was_live, was_blocking): (bool, bool) = (flags & LIVE != 0, flags & BLOCKS != 0);
    if live == was_live && blocks == was_blocking {
        return false;
    }
    let first: usize = reached.len();
    if live != was_live {
        if live {
            header.lifetime.flags.fetch_or(LIVE, Ordering::SeqCst);
        } else {
            header.lifetime.flags.fetch_and(!LIVE, Ordering::SeqCst);
        }
        let delta: i64 = if live { 1 } else { -1 };
        let before: usize = reached.len();
        for child in sched.children() {
            add(&child.header().lifetime.edges, delta);
            reached.push((child, !live));
        }
        for member in sched.creations() {
            let had: bool = flags_of(member.header()) & BY_CREATOR != 0;
            if had != live {
                if live {
                    member.header().lifetime.flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
                } else {
                    member.header().lifetime.flags.fetch_and(!BY_CREATOR, Ordering::SeqCst);
                }
                add(&member.header().lifetime.edges, delta);
                reached.push((member.clone(), !live));
            }
        }
        if sched.registered {
            for target in header.targets.iter().filter_map(WeakNodeRef::upgrade) {
                add(&target.header().lifetime.edges, delta);
                reached.push((target, !live));
            }
        }
        if live {
            // H1 of `docs/tla/Lifetimes.tla`: the increments are made under this lock; a claimed target's trial
            // learns of its own.
            crate::engine::sync::fence(Ordering::SeqCst);
            for (after, _) in &reached[before..] {
                flag_if_claimed(after.header());
            }
        } else {
            crate::engine::lifetime::op::count_falls((reached.len() - before) as u64);
        }
    }
    if blocks != was_blocking {
        if blocks {
            header.lifetime.flags.fetch_or(BLOCKS, Ordering::SeqCst);
        } else {
            header.lifetime.flags.fetch_and(!BLOCKS, Ordering::SeqCst);
        }
        let delta: i64 = if blocks { 1 } else { -1 };
        for child in sched.children() {
            add(&child.header().lifetime.blocked, delta);
            reached.push((child, false));
        }
    }
    if live && !was_live {
        // A crossing up that leaves a node it reaches still down marks its node until that cascade is
        // done, so a rise walks below it only then (spec §10.1).
        crate::engine::sync::fence(Ordering::SeqCst);
        let behind: bool = reached[first..].iter().any(|(after, _): &(NodeRef, bool)| {
            let below: &Header = after.header();
            !below.lifetime.scoped.load(Ordering::SeqCst) && flags_of(below) & LIVE == 0
        });
        if behind {
            header.lifetime.flags.fetch_or(INFLIGHT, Ordering::SeqCst);
            crate::engine::lifetime::op::note_marked(Arc::downgrade(node));
        }
    }
    true
}

/// Counts a new child's edge from `parent`, read under the parent's scheduling lock as the child
/// subscribes (spec §11.4 step 7), and passes on the parent's mark.
pub(crate) fn linked(child: &Header, parent: &Header) {
    let flags: u32 = flags_of(parent);
    if flags & LIVE != 0 {
        add(&child.lifetime.edges, 1);
    }
    if flags & BLOCKS != 0 {
        add(&child.lifetime.blocked, 1);
    }
    if flags & ABOVE != 0 {
        child.lifetime.flags.fetch_or(ABOVE | ABOVE_DONE, Ordering::SeqCst);
    }
}

/// Counts a new node's creation edge from `creator`, read under the creator's scheduling lock as the
/// node joins its generation, and passes on the creator's mark.
pub(crate) fn joined(node: &Header, creator: &Header) {
    let flags: u32 = flags_of(creator);
    if flags & LIVE != 0 {
        node.lifetime.flags.fetch_or(BY_CREATOR, Ordering::SeqCst);
        add(&node.lifetime.edges, 1);
    }
    if flags & ABOVE != 0 {
        node.lifetime.flags.fetch_or(ABOVE | ABOVE_DONE, Ordering::SeqCst);
    }
}

/// Registers `node` as a writer of `targets`: the marks first, so a fall on the loop the new edges may
/// close sees them, then the edges, counted under the writer's own lock (spec §10.1, §11.4 step 1).
pub(crate) fn add_writer(node: &NodeRef, targets: &[NodeRef]) {
    let mut seen: Vec<NodeRef> = Vec::new();
    spread(node, BELOW, BELOW_DONE, &mut seen);
    for target in targets {
        spread(target, ABOVE, ABOVE_DONE, &mut seen);
    }
    drop(seen);
    let mut reached: Vec<NodeRef> = Vec::new();
    {
        let mut sched: SchedGuard<'_> = node.header().lock_sched();
        sched.registered = true;
        let live: bool = flags_of(node.header()) & LIVE != 0;
        for target in targets {
            target.header().lifetime.writers.lock().push(Arc::downgrade(node));
            if live {
                add(&target.header().lifetime.edges, 1);
                reached.push(target.clone());
            }
        }
    }
    // The creation returns its handle once the targets, and what lags below them, are in line.
    if !reached.is_empty() {
        rise(&reached);
    }
}

/// Sets `mark` on `from` and all it reaches down (`ABOVE`) or up (`BELOW`) by parent and creation edges;
/// `done` once all it reaches is marked, so a spread meeting one under way walks on instead of trusting it.
fn spread(from: &NodeRef, mark: u32, done: u32, seen: &mut Vec<NodeRef>) {
    let mut stack: Vec<(NodeRef, bool)> = vec![(from.clone(), false)];
    let mut next: Vec<NodeRef> = Vec::new();
    while let Some((node, finished)) = stack.pop() {
        let header: &Header = node.header();
        if finished {
            header.lifetime.flags.fetch_or(done, Ordering::SeqCst);
            seen.push(node);
            continue;
        }
        if flags_of(header) & done != 0 {
            seen.push(node);
            continue;
        }
        // Set before the edges are read, under the lock a new child or creation reads it under.
        header.lifetime.flags.fetch_or(mark, Ordering::SeqCst);
        if mark == ABOVE {
            let mut sched: SchedGuard<'_> = header.lock_sched();
            next.extend(sched.children());
            next.extend(sched.creations().cloned());
        } else {
            if let Some(parents) = header.parents.lock().as_ref() {
                next.extend(parents.iter().cloned());
            }
            if let Some(creator) = header.lifetime.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade) {
                next.push(creator);
            }
        }
        stack.push((node, true));
        stack.extend(next.drain(..).map(|after: NodeRef| (after, false)));
    }
}

/// Takes back a writer's edges as it is freed: its targets lose its support.
pub(crate) fn writer_freed(header: &Header, registered: bool) {
    if !registered || flags_of(header) & LIVE == 0 {
        return;
    }
    for target in header.targets.iter().filter_map(WeakNodeRef::upgrade) {
        add(&target.header().lifetime.edges, -1);
        crate::engine::lifetime::op::count_falls(1);
        settle_later(target, true);
    }
}

/// Whether support currently holds the node.
pub(crate) fn is_held(header: &Header) -> bool {
    header.lifetime.support.lock().is_some()
}

/// Warns if support keeps the node running as a memo that nothing reads; for when it loses a reader.
pub(crate) fn check_unread(header: &Header) {
    // A node support cannot hold is never such a memo, and is answered without a lock (spec §10.1).
    if !header.lifetime.supportable {
        return;
    }
    if let Some(site) = unread(header) {
        crate::engine::diag::unread_memo(site);
    }
}

/// The site of a memo that support keeps running though nothing reads it, for the warning.
fn unread(header: &Header) -> Option<&'static crate::Site> {
    if header.is_unit
        || !header.targets.is_empty()
        || header.lifetime.anchors.load(Ordering::SeqCst) & !RISING > 0
        || header.lifetime.captured.load(Ordering::SeqCst) > 0
        || !is_held(header)
    {
        return None;
    }
    let readers: bool = header.changes.lock().as_ref().is_some_and(|sender: &ChangeSender| sender.receiver_count() > 0);
    (!readers && !header.lock_sched().has_subscribers()).then_some(header.site)
}

/// Marks `node` scoped: support and its run's generation let go of it, and only its own
/// handles support it from now on (spec §10.2).
pub(crate) fn scope(node: &NodeRef) {
    let _op: Operation = crate::engine::lifetime::op::enter();
    let header: &Header = node.header();
    header.lifetime.scoped.store(true, Ordering::SeqCst);
    let creator: Option<NodeRef> = header.lifetime.held_by.lock().take().and_then(|weak: WeakNodeRef| weak.upgrade());
    let released: Option<NodeRef> = creator.as_ref().and_then(|creator: &NodeRef| {
        let mut sched: SchedGuard<'_> = creator.header().lock_sched();
        let removed: Option<NodeRef> = sched.remove_creation(header.id);
        if removed.is_some() {
            creation_lost(header);
        }
        drop(sched);
        removed
    });
    if released.is_some() {
        lost_creator(header);
    }
    crate::engine::lifetime::op::defer_resume(node);
    settle_later(node.clone(), true);
    drop(released);
    drop(creator);
}

/// Takes back the creation edges of the nodes `let_go` names in `list`, under their creator's lock (H1 of `Lifetimes.tla`).
pub(crate) fn creations_lost(list: &[NodeRef], let_go: LetGo) {
    for node in let_go.of(list) {
        creation_lost(node.header());
    }
}

/// Takes back the creation edge of a node its creator lets go of, under the creator's lock (H1 of `Lifetimes.tla`).
pub(crate) fn creation_lost(header: &Header) {
    if header.lifetime.flags.fetch_and(!BY_CREATOR, Ordering::SeqCst) & BY_CREATOR != 0 {
        add(&header.lifetime.edges, -1);
        header.lifetime.flags.fetch_or(LOST_CREATOR, Ordering::SeqCst);
    }
}

/// Whether a node its creator let go of lost a counted edge with it; true once, for the release to settle.
fn lost_creator(header: &Header) -> bool {
    let lost: bool = header.lifetime.flags.fetch_and(!LOST_CREATOR, Ordering::SeqCst) & LOST_CREATOR != 0;
    // A release that took no edge back under the creator's lock takes it back here.
    let late: bool = header.lifetime.flags.fetch_and(!BY_CREATOR, Ordering::SeqCst) & BY_CREATOR != 0;
    if late {
        add(&header.lifetime.edges, -1);
    }
    if lost || late {
        crate::engine::lifetime::op::count_falls(1);
    }
    lost || late
}

/// Releases a run's generation: each member settles the creation edge it lost.
pub(crate) fn release_generation(members: Vec<NodeRef>) {
    if members.is_empty() {
        return;
    }
    let _op: Operation = crate::engine::lifetime::op::enter();
    for member in members {
        *member.header().lifetime.held_by.lock() = None;
        crate::engine::lifetime::op::defer_resume(&member);
        if lost_creator(member.header()) {
            settle_later(member, true);
        }
    }
}

// Ages of trials, which decide which of two that meet goes on. Unique and only compared, never
// waited on, so loom need not see them.
#[allow(clippy::disallowed_types)]
static AGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A trial deletion under way: the nodes it claimed leave their settling to it (spec §10.1).
pub(crate) struct Trial {
    /// Of two trials that meet, the older goes on.
    age: u64,
    /// Candidates younger trials handed over; `None` once it takes no more.
    handed: Mutex<Option<Vec<NodeRef>>>,
    /// A claimed creator let go of creations since the walk read its edges.
    dirty: AtomicBool,
    /// An increment reached a node it claimed: it lets go of nothing more and carries the increment out.
    flagged: AtomicBool,
    /// Its claims are gone and every node it claimed is in line: the rises it was flagged by are done.
    carried: AtomicBool,
}

impl Trial {
    fn new() -> Trial {
        Trial {
            age: AGES.fetch_add(1, Ordering::Relaxed),
            handed: Mutex::new(Some(Vec::new())),
            dirty: AtomicBool::new(false),
            flagged: AtomicBool::new(false),
            carried: AtomicBool::new(false),
        }
    }

    /// Records that a claimed node let go of creation edges the walk may have counted.
    pub(crate) fn lost_edges(&self) {
        self.dirty.store(true, Ordering::SeqCst);
    }

    /// A trial for the tests of other modules.
    #[cfg(test)]
    pub(crate) fn fresh() -> Arc<Trial> {
        Arc::new(Trial::new())
    }

    /// Whether a claimed node let go of creation edges.
    #[cfg(test)]
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::SeqCst)
    }
}

/// A node a trial claimed, with what it read under the node's lock.
struct Member {
    node: NodeRef,
    anchored: bool,
    edges: i64,
    /// The looped nodes its supported out-edges reach; none for an anchor, which keeps them anyway.
    out: Vec<NodeRef>,
}

enum Claim {
    Took(Member),
    Skip,
    Older(Arc<Trial>),
}

enum Outcome {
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
            let id: NodeId = node.header().id;
            if !roots.iter().any(|known: &NodeRef| known.header().id == id) && needs_trial(&node) {
                roots.push(node);
            }
        }
        if roots.is_empty() {
            break;
        }
        let trial: Arc<Trial> = Arc::new(Trial::new());
        let outcome: Outcome = attempt(&trial, &roots);
        let handed: Vec<NodeRef> = trial.handed.lock().take().unwrap_or_default();
        pending.extend(handed);
        match outcome {
            Outcome::Done { flagged: false } => {}
            Outcome::Done { flagged: true } | Outcome::Again => pending.extend(roots),
            Outcome::Stopped(older) => {
                let mut taken: crate::engine::sync::MutexGuard<'_, Option<Vec<NodeRef>>> = older.handed.lock();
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
fn needs_trial(node: &NodeRef) -> bool {
    let header: &Header = node.header();
    let flags: u32 = flags_of(header);
    if flags & (LIVE | LOOPED) != LIVE | LOOPED || is_anchor(header) {
        return false;
    }
    let outside = |other: &NodeRef| -> bool { flags_of(other.header()) & (LIVE | LOOPED) != LIVE | LOOPED };
    let supported = |other: &NodeRef| -> bool { flags_of(other.header()) & LIVE != 0 };
    if header
        .parents
        .lock()
        .as_ref()
        .is_some_and(|parents: &Parents| parents.iter().any(|p: &NodeRef| supported(p) && outside(p)))
    {
        return false;
    }
    if flags & BY_CREATOR != 0
        && let Some(creator) = header.lifetime.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade)
        && outside(&creator)
    {
        return false;
    }
    let writers: Vec<NodeRef> = header.lifetime.writers.lock().iter().filter_map(WeakNodeRef::upgrade).collect();
    !writers.iter().any(|w: &NodeRef| supported(w) && outside(w))
}

/// One trial from `roots`: claims the supported looped nodes they reach, subtracts the edges between
/// them, keeps what is still counted from outside and what that reaches, and lets go of the rest.
fn attempt(trial: &Arc<Trial>, roots: &[NodeRef]) -> Outcome {
    let mut members: Vec<Member> = Vec::new();
    let mut index: HashMap<NodeId, usize> = HashMap::new();
    let mut stack: Vec<NodeRef> = roots.to_vec();
    while let Some(node) = stack.pop() {
        let id: NodeId = node.header().id;
        if index.contains_key(&id) {
            continue;
        }
        match claim(&node, trial) {
            Claim::Skip => {}
            Claim::Older(older) => {
                release(trial, &members);
                crate::engine::diag::trial(roots.len(), members.len(), 0, true);
                return Outcome::Stopped(older);
            }
            Claim::Took(member) => {
                for after in &member.out {
                    if !index.contains_key(&after.header().id) {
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
        for after in &member.out {
            if let Some(&at) = index.get(&after.header().id) {
                internal[at] += 1;
            }
        }
    }
    let mut kept: Vec<bool> =
        members.iter().zip(&internal).map(|(m, inside): (&Member, &i64)| m.anchored || m.edges > *inside).collect();
    keep_reached(&members, &index, &mut kept);
    // An increment that lands on a claimed node after its count was read flags the trial instead of
    // crossing it; the counts are not read again.
    if trial.dirty.load(Ordering::SeqCst) {
        release(trial, &members);
        crate::engine::diag::trial(roots.len(), members.len(), 0, false);
        return Outcome::Again;
    }
    let mut reached: Vec<(NodeRef, bool)> = Vec::new();
    let mut let_go: usize = 0;
    for (member, _) in members.iter().zip(&kept).filter(|(_, kept): &(&Member, &bool)| !**kept) {
        let header: &Header = member.node.header();
        let mut change: Change = Change::default();
        {
            let mut sched: SchedGuard<'_> = header.lock_sched();
            // Once a flag is up the trial lets go of nothing more.
            if trial.flagged.load(Ordering::SeqCst) {
                break;
            }
            let blocks: bool = flags_of(header) & BLOCKS != 0;
            // H1 of `Lifetimes.tla`: the decrements are made before the lock is released.
            apply(&member.node, &mut sched, false, blocks, &mut reached);
            hold(&member.node, &mut change);
        }
        change.finish(header);
        let_go += 1;
    }
    for (node, fell) in reached {
        settle_later(node, fell);
    }
    release(trial, &members);
    let flagged: bool = trial.flagged.load(Ordering::SeqCst);
    crate::engine::diag::trial(roots.len(), members.len(), let_go, false);
    Outcome::Done { flagged }
}

/// Marks kept everything a kept member reaches among the members.
fn keep_reached(members: &[Member], index: &HashMap<NodeId, usize>, kept: &mut [bool]) {
    let mut stack: Vec<usize> = (0..members.len()).filter(|at: &usize| kept[*at]).collect();
    while let Some(at) = stack.pop() {
        for after in &members[at].out {
            if let Some(&next) = index.get(&after.header().id)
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
fn claim(node: &NodeRef, trial: &Arc<Trial>) -> Claim {
    let header: &Header = node.header();
    loop {
        let mut sched: SchedGuard<'_> = header.lock_sched();
        match sched.claim.as_ref() {
            None => {
                if flags_of(header) & LIVE == 0 {
                    return Claim::Skip;
                }
                sched.claim = Some(trial.clone());
                *header.lifetime.trial.lock() = Some(trial.clone());
                // Before the counts are read: an increment after the read sees the claim and flags the trial.
                header.lifetime.flags.fetch_or(CLAIMED, Ordering::SeqCst);
                let anchored: bool = is_anchor(header);
                let edges: i64 = count(&header.lifetime.edges);
                let mut out: Vec<NodeRef> = Vec::new();
                if !anchored {
                    out.extend(sched.children());
                    out.extend(
                        sched.creations().filter(|m: &&NodeRef| flags_of(m.header()) & BY_CREATOR != 0).cloned(),
                    );
                    if sched.registered {
                        out.extend(header.targets.iter().filter_map(WeakNodeRef::upgrade));
                    }
                    out.retain(|after: &NodeRef| looped(after.header()));
                }
                return Claim::Took(Member { node: node.clone(), anchored, edges, out });
            }
            Some(other) if Arc::ptr_eq(other, trial) => return Claim::Skip,
            Some(other) if other.age < trial.age => return Claim::Older(other.clone()),
            Some(_) => {
                drop(sched);
                crate::engine::sync::yield_now();
            }
        }
    }
}

/// Carries out the trial: lets go of its claims, then brings every node it claimed in line with its count
/// on this thread, so a rise it was flagged by holds again what it reaches; only then are those rises done.
fn release(trial: &Trial, members: &[Member]) {
    let mut owed: Vec<u8> = Vec::with_capacity(members.len());
    for member in members {
        let header: &Header = member.node.header();
        let mut sched: SchedGuard<'_> = header.lock_sched();
        sched.claim = None;
        *header.lifetime.trial.lock() = None;
        header.lifetime.flags.fetch_and(!CLAIMED, Ordering::SeqCst);
        owed.push(std::mem::take(&mut sched.owed));
    }
    for (member, owed) in members.iter().zip(owed) {
        settle_now(&member.node, owed & OWED_FALL != 0);
    }
    trial.carried.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handle::SourceNode;
    use crate::api::options::{Implicit, Options, Shape};
    use crate::api::site::SiteCounter;

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SiteCounter = SiteCounter::new();
    static SITE: crate::Site =
        crate::Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

    /// A source node, which needs no runtime, anchored by its handle.
    fn source() -> SourceNode<u32> {
        crate::expand::create::source(&SITE, 0, Options::new(Shape::new()), |_: Implicit<u32>| None)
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
                edges: count(&header.lifetime.edges),
                blocked: count(&header.lifetime.blocked),
                anchors: header.lifetime.anchors.load(Ordering::SeqCst),
            }
        }

        fn restore(&self, header: &Header) {
            header.lifetime.flags.store(self.flags, Ordering::SeqCst);
            header.lifetime.edges.store(self.edges as u64, Ordering::SeqCst);
            header.lifetime.blocked.store(self.blocked as u64, Ordering::SeqCst);
            header.lifetime.anchors.store(self.anchors, Ordering::SeqCst);
        }
    }

    /// Puts `header`'s counts to `flags` and no edges.
    fn reset(header: &Header, flags: u32) {
        header.lifetime.flags.store(flags, Ordering::SeqCst);
        header.lifetime.edges.store(0, Ordering::SeqCst);
        header.lifetime.blocked.store(0, Ordering::SeqCst);
    }

    #[test]
    fn a_new_edge_counts_what_its_parent_is_and_passes_on_its_marks() {
        let (parent, child): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (p, c): (NodeRef, NodeRef) = (parent.node.erased(), child.node.erased());
        let (before_p, before_c): (Counts, Counts) = (Counts::of(p.header()), Counts::of(c.header()));
        let marked: u32 = ABOVE | ABOVE_DONE;
        // What the parent is, the edges and blocks the child counts, and the flags it ends with.
        let cases: [(u32, i64, i64, u32); 6] = [
            (0, 0, 0, 0),
            (LIVE, 1, 0, 0),
            (BLOCKS, 0, 1, 0),
            (ABOVE, 0, 0, marked),
            (LIVE | BLOCKS | ABOVE, 1, 1, marked),
            (BELOW | BY_CREATOR, 0, 0, 0),
        ];
        for (parent_flags, edges, blocked, flags) in cases {
            reset(p.header(), parent_flags);
            reset(c.header(), 0);
            linked(c.header(), p.header());
            let counted: (i64, i64, u32) =
                (count(&c.header().lifetime.edges), count(&c.header().lifetime.blocked), flags_of(c.header()));
            assert_eq!(counted, (edges, blocked, flags), "a parent marked {parent_flags}");
        }
        before_p.restore(p.header());
        before_c.restore(c.header());
    }

    #[test]
    fn a_new_member_counts_what_its_creator_is_and_passes_on_its_marks() {
        let (creator, member): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (k, m): (NodeRef, NodeRef) = (creator.node.erased(), member.node.erased());
        let (before_k, before_m): (Counts, Counts) = (Counts::of(k.header()), Counts::of(m.header()));
        let marked: u32 = ABOVE | ABOVE_DONE;
        // What the creator is, the edges the member counts, and the flags it ends with.
        let cases: [(u32, i64, u32); 5] = [
            (0, 0, 0),
            (LIVE, 1, BY_CREATOR),
            (ABOVE, 0, marked),
            (LIVE | ABOVE, 1, BY_CREATOR | marked),
            (BLOCKS | BELOW, 0, 0),
        ];
        for (creator_flags, edges, flags) in cases {
            reset(k.header(), creator_flags);
            reset(m.header(), 0);
            joined(m.header(), k.header());
            let counted: (i64, u32) = (count(&m.header().lifetime.edges), flags_of(m.header()));
            assert_eq!(counted, (edges, flags), "a creator marked {creator_flags}");
        }
        before_k.restore(k.header());
        before_m.restore(m.header());
    }

    #[test]
    fn a_creation_its_creator_lets_go_of_takes_back_its_edge_once() {
        let member: SourceNode<u32> = source();
        let m: NodeRef = member.node.erased();
        let before: Counts = Counts::of(m.header());
        let header: &Header = m.header();
        reset(header, BY_CREATOR);
        header.lifetime.edges.store(1, Ordering::SeqCst);
        creation_lost(header);
        assert_eq!((count(&header.lifetime.edges), flags_of(header)), (0, LOST_CREATOR));
        // With no creation edge counted, nothing is taken back.
        creation_lost(header);
        assert_eq!((count(&header.lifetime.edges), flags_of(header)), (0, LOST_CREATOR));
        reset(header, LIVE);
        creation_lost(header);
        assert_eq!((count(&header.lifetime.edges), flags_of(header)), (0, LIVE));
        before.restore(header);
    }

    #[test]
    fn a_node_its_creator_let_go_of_settles_the_edge_it_lost_once() {
        let member: SourceNode<u32> = source();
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
            header.lifetime.edges.store(1, Ordering::SeqCst);
            let falls_before: u64 = crate::engine::lifetime::op::falls();
            assert_eq!(lost_creator(header), settles, "flags {flags}");
            assert_eq!(count(&header.lifetime.edges), edges, "edges after {flags}");
            assert_eq!(flags_of(header) & (LOST_CREATOR | BY_CREATOR), 0, "flags after {flags}");
            assert_eq!(crate::engine::lifetime::op::falls() - falls_before, falls, "falls after {flags}");
        }
        before.restore(header);
    }

    #[test]
    fn a_trial_notes_that_a_claimed_creator_let_go_of_creations() {
        let trial: Trial = Trial::new();
        assert!(!trial.dirty.load(Ordering::SeqCst));
        trial.lost_edges();
        assert!(trial.dirty.load(Ordering::SeqCst));
    }

    #[test]
    fn a_new_writer_counts_an_edge_on_its_targets_only_while_it_is_supported() {
        let (writer, target): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (w, t): (NodeRef, NodeRef) = (writer.node.erased(), target.node.erased());
        let (before_w, before_t): (Counts, Counts) = (Counts::of(w.header()), Counts::of(t.header()));
        for (writer_flags, edges) in [(0, 0), (LIVE, 1), (LIVE | BLOCKS, 1), (BLOCKS, 0)] {
            reset(w.header(), writer_flags);
            reset(t.header(), 0);
            add_writer(&w, std::slice::from_ref(&t));
            assert_eq!(count(&t.header().lifetime.edges), edges, "a writer marked {writer_flags}");
            assert!(w.header().lock_sched().registered);
            t.header().lifetime.writers.lock().clear();
        }
        before_w.restore(w.header());
        before_t.restore(t.header());
    }

    #[test]
    fn a_freed_writer_takes_back_its_edges_only_if_it_registered_supported() {
        let target: SourceNode<u32> = source();
        let t: NodeRef = target.node.erased();
        let writer: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(&t));
        let w: NodeRef = writer.node.erased();
        let (before_w, before_t): (Counts, Counts) = (Counts::of(w.header()), Counts::of(t.header()));
        let _op: Operation = crate::engine::lifetime::op::enter();
        assert_eq!(count(&t.header().lifetime.edges), 1, "creation counted the edge");
        // Whether it registered, the flags it was freed with, and the edges its target is left with.
        for (registered, writer_flags, edges) in
            [(true, LIVE, 0), (true, LIVE | BLOCKS, 0), (false, LIVE, 1), (true, 0, 1)]
        {
            reset(w.header(), writer_flags);
            t.header().lifetime.edges.store(1, Ordering::SeqCst);
            let falls_before: u64 = crate::engine::lifetime::op::falls();
            writer_freed(w.header(), registered);
            let fell: u64 = crate::engine::lifetime::op::falls() - falls_before;
            assert_eq!(
                (count(&t.header().lifetime.edges), fell),
                (edges, u64::from(edges == 0)),
                "{registered} {writer_flags}"
            );
            t.header().lifetime.flags.store(before_t.flags, Ordering::SeqCst);
        }
        before_w.restore(w.header());
        before_t.restore(t.header());
    }

    #[test]
    fn support_holds_a_node_while_it_keeps_a_reference_to_it() {
        let node: SourceNode<u32> = source();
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
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let before: Counts = memo(&n);
        let header: &Header = n.header();
        assert_eq!(unread(header).map(|site: &crate::Site| site.line), Some(SITE.line), "kept by support alone");
        // An anchor or a rise under way that is not one, a capture, or a hold it lacks.
        header.lifetime.anchors.store(RISING, Ordering::SeqCst);
        assert!(unread(header).is_some(), "a rise not done anchors nothing yet");
        header.lifetime.anchors.store(1, Ordering::SeqCst);
        assert!(unread(header).is_none(), "an anchor");
        header.lifetime.anchors.store(0, Ordering::SeqCst);
        header.lifetime.captured.store(1, Ordering::SeqCst);
        assert!(unread(header).is_none(), "a capture");
        header.lifetime.captured.store(0, Ordering::SeqCst);
        header.lifetime.support.lock().take();
        assert!(unread(header).is_none(), "not held");
        unmemo(&n, &before);

        let unit: SourceNode<()> =
            crate::expand::create::source(&SITE, (), Options::new(Shape::new()), |_: Implicit<()>| None);
        let u: NodeRef = unit.node.erased();
        let before_unit: Counts = memo(&u);
        assert!(unread(u.header()).is_none(), "a unit node has no value to read");
        unmemo(&u, &before_unit);

        let target: SourceNode<u32> = source();
        let t: NodeRef = target.node.erased();
        let writer: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(&t));
        let w: NodeRef = writer.node.erased();
        let before_writer: Counts = memo(&w);
        assert!(unread(w.header()).is_none(), "a writer is read through its targets");
        unmemo(&w, &before_writer);
    }

    /// Clears what a trial's claim of `node` set, as the trial's release would.
    fn unclaim(node: &NodeRef) {
        let header: &Header = node.header();
        header.lock_sched().claim = None;
        *header.lifetime.trial.lock() = None;
    }

    /// `claim`, except that a holder the trial wrongly waits for lets go after a while instead of hanging the test.
    fn claim_safely(node: &NodeRef, trial: &Arc<Trial>) -> Claim {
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
            guard.header().lock_sched().claim = None;
        });
        let answer: Claim = claim(node, trial);
        done.store(true, Ordering::SeqCst);
        releaser.join().unwrap();
        answer
    }

    /// Whether `claim` found `node` claimed by `other` and gave way to it.
    fn gives_way_to(node: &NodeRef, trial: &Arc<Trial>, other: &Arc<Trial>) -> bool {
        node.header().lock_sched().claim = Some(other.clone());
        let answer: bool = matches!(claim_safely(node, trial), Claim::Older(held) if Arc::ptr_eq(&held, other));
        node.header().lock_sched().claim = None;
        answer
    }

    #[test]
    fn a_trial_claims_a_supported_node_once_and_reads_its_counts_and_looped_out_edges() {
        let (target, other, writer): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) =
            (source(), source(), source());
        let (t, o, w): (NodeRef, NodeRef, NodeRef) = (target.node.erased(), other.node.erased(), writer.node.erased());
        let (before_t, before_o, before_w): (Counts, Counts, Counts) =
            (Counts::of(t.header()), Counts::of(o.header()), Counts::of(w.header()));
        let trial: Arc<Trial> = Arc::new(Trial::new());
        // Nothing supports it: nothing to claim.
        reset(t.header(), BELOW);
        assert!(matches!(claim(&t, &trial), Claim::Skip));
        assert!(t.header().lock_sched().claim.is_none() && flags_of(t.header()) & CLAIMED == 0);
        // Supported and not on a loop, it is claimed with its edge count; a second claim of it is a skip.
        reset(t.header(), LIVE);
        t.header().lifetime.anchors.store(0, Ordering::SeqCst);
        t.header().lifetime.edges.store(3, Ordering::SeqCst);
        let Claim::Took(member) = claim(&t, &trial) else { panic!("a supported node is claimed") };
        assert_eq!((member.anchored, member.edges, member.out.len()), (false, 3, 0));
        assert_eq!(flags_of(t.header()), LIVE | CLAIMED);
        assert!(t.header().lock_sched().claim.as_ref().is_some_and(|held: &Arc<Trial>| Arc::ptr_eq(held, &trial)));
        assert!(matches!(claim_safely(&t, &trial), Claim::Skip), "its own claim");
        unclaim(&t);

        // A node that writes looped nodes reaches them, unless an anchor keeps it anyway.
        let writer_of: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(&o));
        let x: NodeRef = writer_of.node.erased();
        let before_x: Counts = Counts::of(x.header());
        reset(o.header(), LOOPED);
        for (anchors, reaches) in [(0, 1), (1, 0)] {
            reset(x.header(), LIVE);
            x.header().lifetime.anchors.store(anchors, Ordering::SeqCst);
            let Claim::Took(member) = claim(&x, &trial) else { panic!("claimed") };
            assert_eq!((member.anchored, member.out.len()), (anchors > 0, reaches), "{anchors} anchors");
            unclaim(&x);
        }
        reset(o.header(), 0);
        reset(x.header(), LIVE);
        x.header().lifetime.anchors.store(0, Ordering::SeqCst);
        let Claim::Took(member) = claim(&x, &trial) else { panic!("claimed") };
        assert_eq!(member.out.len(), 0, "it reaches only looped nodes");
        unclaim(&x);

        // The nodes its runs created, that it counts an edge to, are reached; others are not.
        let (held, free): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (h, f): (NodeRef, NodeRef) = (held.node.erased(), free.node.erased());
        let (before_h, before_f): (Counts, Counts) = (Counts::of(h.header()), Counts::of(f.header()));
        reset(h.header(), LOOPED | BY_CREATOR);
        reset(f.header(), LOOPED);
        reset(w.header(), LIVE);
        w.header().lifetime.anchors.store(0, Ordering::SeqCst);
        w.header().lock_sched().generation.extend([h.clone(), f.clone()]);
        let Claim::Took(member) = claim(&w, &trial) else { panic!("claimed") };
        assert_eq!(member.out.iter().map(|n: &NodeRef| n.header().id).collect::<Vec<_>>(), vec![h.header().id]);
        unclaim(&w);
        w.header().lock_sched().generation.clear();
        before_h.restore(h.header());
        before_f.restore(f.header());

        before_x.restore(x.header());
        before_w.restore(w.header());
        before_o.restore(o.header());
        before_t.restore(t.header());
    }

    #[test]
    fn a_trial_gives_way_to_an_older_one_that_holds_a_node() {
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let before: Counts = Counts::of(n.header());
        reset(n.header(), LIVE);
        let (older, younger): (Arc<Trial>, Arc<Trial>) = (Arc::new(Trial::new()), Arc::new(Trial::new()));
        assert!(older.age < younger.age, "ages grow");
        assert!(gives_way_to(&n, &younger, &older));
        assert!(
            !gives_way_to(&n, &older, &younger),
            "an older trial waits for a younger one, which is not given way to"
        );
        before.restore(n.header());
    }

    /// A candidate as `needs_trial` is asked about it: supported, on a loop, nothing outside counting it.
    fn candidate(node: &NodeRef) -> Counts {
        let before: Counts = Counts::of(node.header());
        reset(node.header(), LIVE | LOOPED);
        node.header().lifetime.anchors.store(0, Ordering::SeqCst);
        before
    }

    #[test]
    fn a_candidate_needs_a_trial_only_while_the_loops_alone_count_it() {
        let (node, writer, creator): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) =
            (source(), source(), source());
        let (n, w, c): (NodeRef, NodeRef, NodeRef) = (node.node.erased(), writer.node.erased(), creator.node.erased());
        let (before_w, before_c): (Counts, Counts) = (Counts::of(w.header()), Counts::of(c.header()));
        let before: Counts = candidate(&n);
        assert!(needs_trial(&n));
        // Not supported, not on a loop, or one of the two alone, or an anchor.
        for flags in [0, LIVE, LOOPED, LIVE | ABOVE, LIVE | BELOW, LOOPED | BLOCKS] {
            reset(n.header(), flags);
            assert!(!needs_trial(&n), "flags {flags}");
        }
        reset(n.header(), LIVE | LOOPED);
        n.header().lifetime.anchors.store(1, Ordering::SeqCst);
        assert!(!needs_trial(&n), "an anchor");
        n.header().lifetime.anchors.store(0, Ordering::SeqCst);
        assert!(needs_trial(&n));

        // A writer counts it from outside the loops unless it is supported on one, or is not supported.
        n.header().lifetime.writers.lock().push(Arc::downgrade(&w));
        for (flags, needs) in [(LIVE, false), (LIVE | ABOVE, false), (LIVE | LOOPED, true), (LOOPED, true), (0, true)] {
            reset(w.header(), flags);
            assert_eq!(needs_trial(&n), needs, "a writer marked {flags}");
        }
        n.header().lifetime.writers.lock().clear();

        // So does the creator that holds it, if it counted an edge to it.
        *n.header().lifetime.held_by.lock() = Some(Arc::downgrade(&c));
        for (own, creator_flags, needs) in [
            (LIVE | LOOPED | BY_CREATOR, LIVE, false),
            (LIVE | LOOPED | BY_CREATOR, LIVE | LOOPED, true),
            (LIVE | LOOPED | BY_CREATOR, 0, false),
            (LIVE | LOOPED, LIVE, true),
        ] {
            reset(n.header(), own);
            reset(c.header(), creator_flags);
            assert_eq!(needs_trial(&n), needs, "{own} held by {creator_flags}");
        }
        *n.header().lifetime.held_by.lock() = None;
        before_c.restore(c.header());
        before_w.restore(w.header());
        before.restore(n.header());
    }

    #[test]
    fn what_a_kept_member_reaches_is_kept() {
        let (a, b, c, d): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) =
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
    fn writes_into(to: &NodeRef) -> (SourceNode<u32>, NodeRef) {
        let writer: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(to));
        let node: NodeRef = writer.node.erased();
        (writer, node)
    }

    #[test]
    fn trials_let_go_of_every_candidate_that_needs_one_and_of_no_other() {
        let (first, second, lone): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) = (source(), source(), source());
        let (b1, b2, l): (NodeRef, NodeRef, NodeRef) = (first.node.erased(), second.node.erased(), lone.node.erased());
        let ((_w1, a1), (_w2, a2)): ((SourceNode<u32>, NodeRef), (SourceNode<u32>, NodeRef)) =
            (writes_into(&b1), writes_into(&b2));
        let all: [&NodeRef; 5] = [&a1, &b1, &a2, &b2, &l];
        let before: Vec<Counts> = all.iter().map(|node: &&NodeRef| Counts::of(node.header())).collect();
        for node in [&a1, &a2] {
            reset(node.header(), LIVE | LOOPED);
            node.header().lifetime.anchors.store(0, Ordering::SeqCst);
        }
        for node in [&b1, &b2] {
            reset(node.header(), LIVE | LOOPED);
            node.header().lifetime.anchors.store(0, Ordering::SeqCst);
            node.header().lifetime.edges.store(1, Ordering::SeqCst);
        }
        // Supported with nothing counting it, but on no loop: no trial may take it.
        reset(l.header(), LIVE);
        l.header().lifetime.anchors.store(0, Ordering::SeqCst);
        trials(vec![a1.clone(), a2.clone(), l.clone()]);
        let live: Vec<bool> = all.iter().map(|node: &&NodeRef| flags_of(node.header()) & LIVE != 0).collect();
        assert_eq!(live, vec![false, false, false, false, true], "both chains were let go, and the lone node was not");
        for (node, counts) in all.iter().zip(&before) {
            counts.restore(node.header());
        }
    }

    /// A node with `anchors` anchors, `edges` and `blocked` counts, scoped or not, and no flags.
    fn counted(header: &Header, anchors: usize, edges: i64, blocked: i64, scoped: bool, flags: u32) {
        header.lifetime.anchors.store(anchors, Ordering::SeqCst);
        header.lifetime.edges.store(edges as u64, Ordering::SeqCst);
        header.lifetime.blocked.store(blocked as u64, Ordering::SeqCst);
        header.lifetime.scoped.store(scoped, Ordering::SeqCst);
        header.lifetime.flags.store(flags, Ordering::SeqCst);
    }

    #[test]
    fn support_reaches_a_node_an_anchor_or_an_unblocked_edge_holds_and_blocks_what_is_scoped_or_blocked() {
        let node: SourceNode<u32> = source();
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
                derive(header),
                expected,
                "{anchors} anchors, {edges} edges, {blocked} blocked, scoped {scoped}"
            );
            assert_eq!(is_anchor(header), anchors & !RISING > 0, "{anchors} anchors");
        }
        // Whether the flags lag the counts.
        counted(header, 0, 0, 0, false, 0);
        assert!(!stale(header));
        counted(header, 0, 0, 0, false, LIVE);
        assert!(stale(header), "flagged live, counts say not");
        counted(header, 0, 1, 0, false, 0);
        assert!(stale(header), "counts say live, not flagged");
        counted(header, 0, 1, 0, false, LIVE);
        assert!(!stale(header));
        counted(header, 0, 1, 0, true, 0);
        assert!(stale(header), "counts say blocks, not flagged");
        counted(header, 0, 1, 0, true, BLOCKS);
        assert!(!stale(header));
        counted(header, 0, 0, 0, false, BLOCKS);
        assert!(stale(header), "flagged blocks, counts say not");
        counted(header, 0, 0, 0, false, LOOPED | CLAIMED | BY_CREATOR);
        assert!(!stale(header), "other flags are no lag");
        before.restore(header);
        header.lifetime.scoped.store(scoped_before, Ordering::SeqCst);
    }

    #[test]
    fn a_ghost_is_no_anchor_and_reached_by_no_support() {
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let header: &Header = n.header();
        counted(header, 1, 1, 0, false, 0);
        assert!(is_anchor(header) && derive(header).0);
        header.transition(crate::engine::graph::node::phase::GHOST, crate::engine::graph::node::phase::PENDING);
        assert!(!is_anchor(header) && !derive(header).0);
    }

    #[test]
    fn a_rise_from_zero_marks_the_count_until_it_is_done() {
        let node: SourceNode<u32> = source();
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
        let (target, scoped, writer): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) =
            (source(), source(), source());
        let (t, s): (NodeRef, NodeRef) = (target.node.erased(), scoped.node.erased());
        let w_handle: SourceNode<u32> = crate::expand::create::source_writing(&SITE, &[t.clone(), s.clone()]);
        let w: NodeRef = w_handle.node.erased();
        let _ = writer;
        let (before_t, before_s, before_w): (Counts, Counts, Counts) =
            (Counts::of(t.header()), Counts::of(s.header()), Counts::of(w.header()));
        let scoped_before: bool = s.header().lifetime.scoped.load(Ordering::SeqCst);
        let ids = |nodes: &[NodeRef]| -> Vec<NodeId> { nodes.iter().map(|node: &NodeRef| node.header().id).collect() };
        s.header().lifetime.scoped.store(true, Ordering::SeqCst);
        let mut out: Vec<NodeRef> = Vec::new();
        out_edges(w.header(), &mut w.header().lock_sched(), &mut out);
        assert_eq!(ids(&out), vec![t.header().id], "a scoped target is not reached; a plain one is");
        // Nothing already in the list is looked at or dropped.
        let mut kept: Vec<NodeRef> = vec![s.clone()];
        out_edges(w.header(), &mut w.header().lock_sched(), &mut kept);
        assert_eq!(ids(&kept), vec![s.header().id, t.header().id]);
        s.header().lifetime.scoped.store(scoped_before, Ordering::SeqCst);
        before_w.restore(w.header());
        before_s.restore(s.header());
        before_t.restore(t.header());
    }

    #[test]
    fn a_cascade_mark_lifts_once_nothing_below_it_lags_or_is_marked() {
        let (target, other): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (t, o): (NodeRef, NodeRef) = (target.node.erased(), other.node.erased());
        let w_handle: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(&t));
        let w: NodeRef = w_handle.node.erased();
        let _ = &o;
        let (before_t, before_w): (Counts, Counts) = (Counts::of(t.header()), Counts::of(w.header()));
        // Not marked: nothing to lift.
        reset(w.header(), LIVE);
        reset(t.header(), LIVE);
        assert!(!lift(&w));
        // Marked, with what it reaches settled: the mark goes.
        reset(w.header(), LIVE | INFLIGHT);
        assert!(lift(&w));
        assert_eq!(flags_of(w.header()), LIVE);
        // Marked below too: it stays until that lifts.
        reset(w.header(), LIVE | INFLIGHT);
        reset(t.header(), LIVE | INFLIGHT);
        assert!(!lift(&w));
        assert_eq!(flags_of(w.header()), LIVE | INFLIGHT);
        // What it reaches lags its counts: not lifted either.
        reset(t.header(), 0);
        t.header().lifetime.edges.store(1, Ordering::SeqCst);
        t.header().lifetime.anchors.store(0, Ordering::SeqCst);
        assert!(!lift(&w));
        // Not lagging, though not supported: lifted.
        t.header().lifetime.edges.store(0, Ordering::SeqCst);
        assert!(lift(&w));
        before_w.restore(w.header());
        before_t.restore(t.header());
    }

    #[test]
    fn a_lease_ending_counts_its_anchors_like_any_other() {
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let header: &Header = n.header();
        let before: Counts = Counts::of(header);
        add_lease_anchors(header, 3, || n.clone());
        assert_eq!(header.lifetime.anchors.load(Ordering::SeqCst), before.anchors + 3);
        before.restore(header);
    }

    #[test]
    fn a_node_lags_its_counts_only_while_unflagged_and_counted_live() {
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let header: &Header = n.header();
        let before: Counts = Counts::of(header);
        // Flags, anchors and edges, and whether the node is behind its counts.
        for (flags, anchors, edges, behind) in [
            (0, 0, 0, false),
            (0, 1, 0, true),
            (0, 0, 1, true),
            (LIVE, 1, 1, false),
            (LIVE, 0, 0, false),
            (LOOPED, 0, 1, true),
            (CLAIMED, 0, 1, true),
        ] {
            counted(header, anchors, edges, 0, false, flags);
            assert_eq!(lagging(header), behind, "flags {flags}, {anchors} anchors, {edges} edges");
        }
        before.restore(header);
        header.lifetime.scoped.store(false, Ordering::SeqCst);
    }

    #[test]
    fn settling_a_node_brings_its_flags_in_line_and_names_a_candidate_only_after_a_fall_on_a_loop() {
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let header: &Header = n.header();
        let before: Counts = Counts::of(header);
        let _op: Operation = crate::engine::lifetime::op::enter();
        // The counts say live, the flags do not: settling sets them.
        counted(header, 0, 1, 0, false, 0);
        settle_now(&n, false);
        assert_eq!(flags_of(header) & LIVE, LIVE);
        // Whether a fall left the node supported on a loop with nothing outside counting it.
        for (flags, anchors, fell, candidate) in [
            (LIVE | LOOPED, 0, true, true),
            (LIVE | LOOPED, 0, false, false),
            (LIVE | LOOPED, 1, true, false),
            (LIVE | ABOVE, 0, true, false),
            (LIVE, 0, true, false),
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
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let header: &Header = n.header();
        let before: Counts = Counts::of(header);
        assert!(!wait_flagged(), "nothing flagged");
        // Not claimed: nothing to flag.
        reset(header, LIVE);
        assert!(!flag_if_claimed(header));
        // Claimed by a trial the node holds no record of: nothing to flag either.
        reset(header, LIVE | CLAIMED);
        *header.lifetime.trial.lock() = None;
        assert!(!flag_if_claimed(header));
        assert!(!wait_flagged());
        // Claimed by a trial: it is flagged, and a rise waits until it has carried the increment out.
        let trial: Arc<Trial> = Trial::fresh();
        *header.lifetime.trial.lock() = Some(trial.clone());
        // A record of a trial that has let go of its claim is no claim.
        reset(header, LIVE);
        assert!(!flag_if_claimed(header) && !trial.flagged.load(Ordering::SeqCst) && !wait_flagged());
        reset(header, CLAIMED);
        assert!(flag_if_claimed(header));
        trial.carried.store(true, Ordering::SeqCst);
        assert!(wait_flagged());
        trial.flagged.store(false, Ordering::SeqCst);
        trial.carried.store(false, Ordering::SeqCst);
        reset(header, LIVE | CLAIMED);
        assert!(flag_if_claimed(header));
        assert!(trial.flagged.load(Ordering::SeqCst));
        trial.carried.store(true, Ordering::SeqCst);
        assert!(wait_flagged());
        assert!(!wait_flagged(), "each flag is waited for once");
        *header.lifetime.trial.lock() = None;
        before.restore(header);
    }

    #[test]
    fn lifting_marks_goes_on_to_the_marked_nodes_that_waited_for_the_one_lifted() {
        let (target, other): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (t, o): (NodeRef, NodeRef) = (target.node.erased(), other.node.erased());
        let w_handle: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(&t));
        let w: NodeRef = w_handle.node.erased();
        let (before_t, before_w, before_o): (Counts, Counts, Counts) =
            (Counts::of(t.header()), Counts::of(w.header()), Counts::of(o.header()));
        // The writer's mark waited for the target's; `o` is marked and written by nobody.
        reset(w.header(), INFLIGHT);
        reset(t.header(), LIVE | INFLIGHT);
        reset(o.header(), LIVE | INFLIGHT);
        lift_marks(vec![Arc::downgrade(&t)]);
        assert_eq!(flags_of(t.header()), LIVE, "the mark goes");
        assert_eq!(flags_of(w.header()), 0, "and the one that waited for it");
        assert_eq!(flags_of(o.header()), LIVE | INFLIGHT, "no other");
        // A mark that cannot lift yet stays, and holds back those above it.
        let below: SourceNode<u32> = crate::expand::create::source_writing(&SITE, std::slice::from_ref(&t));
        let b: NodeRef = below.node.erased();
        let before_b: Counts = Counts::of(b.header());
        reset(w.header(), LIVE | INFLIGHT);
        reset(t.header(), LIVE | INFLIGHT);
        reset(b.header(), INFLIGHT);
        lift_marks(vec![Arc::downgrade(&b)]);
        assert_eq!(flags_of(b.header()), INFLIGHT, "what it reaches is marked still");
        assert_eq!(flags_of(t.header()), LIVE | INFLIGHT);
        before_b.restore(b.header());
        before_o.restore(o.header());
        before_w.restore(w.header());
        before_t.restore(t.header());
    }

    #[test]
    fn a_claimed_node_leaves_its_settling_and_its_fall_to_its_trial() {
        let node: SourceNode<u32> = source();
        let n: NodeRef = node.node.erased();
        let header: &Header = n.header();
        let before: Counts = Counts::of(header);
        for (fell, owed) in [(false, OWED_SETTLE), (true, OWED_SETTLE | OWED_FALL)] {
            header.lock_sched().claim = Some(Trial::fresh());
            let mut reached: Vec<(NodeRef, bool)> = Vec::new();
            assert!(!settle_one(&n, fell, &mut reached), "a claimed node names no candidate");
            let mut sched: SchedGuard<'_> = header.lock_sched();
            assert_eq!(sched.owed, owed, "a fall of {fell}");
            assert!(reached.is_empty(), "and settles nothing now");
            sched.owed = 0;
            sched.claim = None;
        }
        before.restore(header);
    }

    #[test]
    fn a_crossing_counts_every_node_it_reaches_and_tells_which_of_them_it_let_fall() {
        let target: SourceNode<u32> = source();
        let t: NodeRef = target.node.erased();
        let (writer, p): (SourceNode<u32>, NodeRef) = writes_into(&t);
        let (child, member, other): (SourceNode<u32>, SourceNode<u32>, SourceNode<u32>) =
            (source(), source(), source());
        let (c, m, o): (NodeRef, NodeRef, NodeRef) = (child.node.erased(), member.node.erased(), other.node.erased());
        let all: [&NodeRef; 5] = [&p, &t, &c, &m, &o];
        let before: Vec<Counts> = all.iter().map(|node: &&NodeRef| Counts::of(node.header())).collect();
        let registered: bool = p.header().lock_sched().registered;
        {
            let mut sched: SchedGuard<'_> = p.header().lock_sched();
            sched.registered = true;
            sched.subscribers.insert(c.header().id, Arc::downgrade(&c), crate::access::sub_nodes::SubNodeSet::ALL);
            sched.generation.push(m.clone());
        }
        let ids = |reached: &[(NodeRef, bool)]| -> Vec<(NodeId, bool)> {
            reached.iter().map(|(node, fell): &(NodeRef, bool)| (node.header().id, *fell)).collect()
        };
        let sub = |id: usize| -> NodeId { all[id].header().id };
        let falls_before: u64 = crate::engine::lifetime::op::falls();
        // A fall with one entry already reached: the child, the creation and the target lose an edge.
        reset(p.header(), LIVE);
        reset(c.header(), LIVE);
        counted(c.header(), 0, 1, 0, false, LIVE);
        counted(m.header(), 0, 1, 0, false, LIVE | BY_CREATOR);
        counted(t.header(), 0, 1, 0, false, LIVE);
        let mut reached: Vec<(NodeRef, bool)> = vec![(o.clone(), false)];
        let mut sched: SchedGuard<'_> = p.header().lock_sched();
        assert!(apply(&p, &mut sched, false, false, &mut reached));
        assert_eq!(flags_of(p.header()), 0, "it is no longer supported");
        assert_eq!(ids(&reached), vec![(sub(4), false), (sub(2), true), (sub(3), true), (sub(1), true)]);
        assert_eq!(
            [c.header(), m.header(), t.header()].map(|header: &Header| count(&header.lifetime.edges)),
            [0, 0, 0],
            "each lost the edge"
        );
        assert_eq!(flags_of(m.header()), LIVE, "the creation lost only the creator's hold");
        assert_eq!(crate::engine::lifetime::op::falls() - falls_before, 3, "and each was counted as a fall of its own");
        // A rise counts the same nodes back, and gives the creation the creator's hold again.
        reached.clear();
        counted(c.header(), 0, 0, 0, false, LIVE);
        counted(m.header(), 0, 0, 0, false, LIVE);
        counted(t.header(), 0, 0, 0, false, LIVE);
        assert!(apply(&p, &mut sched, true, false, &mut reached));
        assert_eq!(flags_of(p.header()), LIVE);
        assert_eq!(ids(&reached), vec![(sub(2), false), (sub(3), false), (sub(1), false)]);
        assert_eq!(
            [c.header(), m.header(), t.header()].map(|header: &Header| count(&header.lifetime.edges)),
            [1, 1, 1]
        );
        assert_eq!(flags_of(m.header()), LIVE | BY_CREATOR);
        // Reaching only nodes already up leaves no mark; a creation already held is not counted twice.
        assert_eq!(flags_of(p.header()) & INFLIGHT, 0, "nothing it reached is still down");
        assert!(!apply(&p, &mut sched, true, false, &mut reached), "nothing changed");
        sched.registered = registered;
        sched.generation.clear();
        sched.subscribers.clear();
        drop(sched);
        for (node, counts) in all.iter().zip(&before) {
            counts.restore(node.header());
        }
        drop(writer);
    }

    #[test]
    fn a_node_that_blocks_or_unblocks_alone_is_never_marked_for_what_it_reaches() {
        let (node, child): (SourceNode<u32>, SourceNode<u32>) = (source(), source());
        let (p, c): (NodeRef, NodeRef) = (node.node.erased(), child.node.erased());
        let (before_p, before_c): (Counts, Counts) = (Counts::of(p.header()), Counts::of(c.header()));
        {
            let mut sched: SchedGuard<'_> = p.header().lock_sched();
            sched.subscribers.insert(c.header().id, Arc::downgrade(&c), crate::access::sub_nodes::SubNodeSet::ALL);
        }
        // The child is down and not scoped: a rise would mark the node, a change of blocking does not.
        for was_live in [false, true] {
            counted(p.header(), 0, 0, 0, false, if was_live { LIVE } else { 0 });
            counted(c.header(), 0, 0, 0, false, 0);
            let mut reached: Vec<(NodeRef, bool)> = Vec::new();
            let mut sched: SchedGuard<'_> = p.header().lock_sched();
            assert!(apply(&p, &mut sched, was_live, true, &mut reached));
            assert_eq!(flags_of(p.header()) & INFLIGHT, 0, "was live: {was_live}");
            assert_eq!(count(&c.header().lifetime.blocked), 1, "the child counts the block");
            assert!(reached.iter().all(|(_, fell): &(NodeRef, bool)| !fell), "and it is no fall");
        }
        p.header().lock_sched().subscribers.clear();
        before_p.restore(p.header());
        before_c.restore(c.header());
    }
}
