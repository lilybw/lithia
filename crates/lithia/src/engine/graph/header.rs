// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's header: its identity, policies and the state every value type shares (spec §5).

use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::{ArcCell, AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Mutex, MutexGuard};
use tokio::runtime::Handle;

use crate::api::options::Policies;
use crate::engine::graph::ids::{Atomic, NodeId, RunId, Stamp, WriterId};
use crate::engine::graph::keyed::{Inputs, Key};
use crate::engine::graph::lineage::Lineage;
#[allow(unused_imports)]
use crate::engine::graph::node::{ChangeSender, ChangeSeq, Children, NodeRef, Parents, WeakNodeRef};
use crate::engine::graph::parts::{AsyncBlock, HeaderTail, ParentEdges};
use crate::engine::graph::sched::{Sched, SchedGuard};
use crate::engine::graph::scope::Scope;
use crate::engine::graph::sub_nodes::{SubNodeRecord, SubNodeStamps};
use crate::{Failure, Site};

/// Bits of a node's phase word; its `State` derives from it, and whether it holds an error (spec §5.3).
pub(crate) mod phase {
    /// A run is in flight and has produced no item yet.
    pub(crate) const PENDING: u32 = 1;
    /// The last run panicked, its parents failed the node, or its runtime shut down.
    pub(crate) const FAILED: u32 = 2;
    /// The node was disposed.
    pub(crate) const GHOST: u32 = 4;
    /// The node holds an error: its latest failure, until its next success (spec §3.4).
    pub(crate) const ERRORED: u32 = 8;
    /// Beside `PENDING`, and cleared with it: the node's `Pending` is stabilized, as it is from its creation until its
    /// first item and once a poll leaves a run suspended; a synchronous run's passing `Pending` never is (spec §7.6).
    pub(crate) const STABILIZED_PENDING: u32 = 16;
}

/// What created the node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `node!(value)`: written directly, no runs of its own.
    Source,
    /// `node!(async { … })`: a source fed by one async run.
    AsyncSource,
    /// `node!(|deps| …)`: runs a body on its parents.
    Derived,
}

/// Type-independent part of a node, ending in the parts of its kind, `T`: `KindTail` as it is made, and `dyn
/// HeaderTail` as the engine reaches it, through `Header` (spec §5).
pub(crate) struct HeaderRecord<T: ?Sized> {
    pub(crate) id: NodeId,
    pub(crate) site: &'static Site,
    pub(crate) kind: Kind,
    /// Whether the value type is `()`: the node is an effect.
    pub(crate) is_unit: bool,
    /// The options that shape its behaviour; part of a keyed node's identity.
    pub(crate) shape: Policies,
    pub(crate) version: Atomic<Stamp>,
    pub(crate) phase: AtomicU32,
    /// Its latest failure, held until its next success, whatever its state; changed only under its lock, with
    /// the `ERRORED` bit (spec §3.4).
    pub(crate) error: ArcCell<Failure>,
    /// Id of the current run; stale items are discarded.
    pub(crate) runs: Atomic<RunId>,
    /// Serializes writers; never poisons.
    pub(crate) write: Mutex<()>,
    /// Its change stamps, `version` the newest of them, and its state and error stamps, which the children reading
    /// some of them share (spec §7.6).
    pub(crate) stamps: Arc<crate::engine::graph::sub_nodes::SubNodeStamps>,
    /// The stamps it reads of its parents and a host-node's outputs, if it has either (spec §3.7, §7.6).
    pub(crate) sub_nodes: Option<Box<crate::engine::graph::sub_nodes::SubNodeRecord>>,
    /// The identity it writes under in writer sets: its id, or for a node created in a run, its
    /// lineage, which the same creation in the creator's next run shares (spec §7.4).
    pub(crate) writer: WriterId,
    pub(crate) scope: Arc<Scope>,
    /// The runtime its runs and deferred drops go to, taken as it is freed; none for a plain source that needs none
    /// (`expand/create.rs`, `needs_runtime`), and under loom, whose models run every task on their own executor.
    pub(crate) runtime: Option<Handle>,
    /// What a node created in a run keeps of its creation; empty for a node no run created (spec §7.2, §7.4).
    pub(crate) created: CreatedInRun,
    /// A node its creator has yet to finish deciding: being let go of, in the holdover, or being
    /// reclaimed until its refresh is done (spec §7.2, Creator order).
    pub(crate) undecided: AtomicBool,
    /// The `changes()` channel, made by the first stream.
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    /// Set once a change stream exists, so a change on a node without one takes no lock.
    pub(crate) streamed: AtomicBool,
    /// How long it lives: anchors, support, its generation (spec §10.1).
    pub(crate) lifetime: Sustainers,
    /// What its diagnostics track (spec §12).
    pub(crate) diag: crate::engine::diag::DiagState,
    /// The parts of its kind, ending in its scheduling lock (spec §11.4 step 1).
    pub(crate) parts: T,
}

/// A node's header, of whichever kind, as the engine reaches it.
pub(crate) type Header = HeaderRecord<dyn HeaderTail>;

/// Where a node's chain of single parents begins: a write there may go unframed (spec §7.2, Framing).
pub(crate) enum ChainRoot {
    /// It has no parents.
    Own,
    /// Its one parent's chain begins at this node.
    Of(WeakNodeRef),
    /// It has two parents or `batches: WHOLE`: no unframed write reaches it.
    Joined,
}

impl ChainRoot {
    /// The chain root of a node with `parents`, sorted and distinct.
    pub(crate) fn of(parents: &[NodeRef], whole: bool) -> ChainRoot {
        match parents {
            [] => ChainRoot::Own,
            [parent] if !whole => match parent.header().chain_root() {
                ChainRoot::Own => ChainRoot::Of(Arc::downgrade(parent)),
                ChainRoot::Of(root) => ChainRoot::Of(root.clone()),
                ChainRoot::Joined => ChainRoot::Joined,
            },
            _ => ChainRoot::Joined,
        }
    }
}

/// The node `node`'s chain begins at, if one does and it is alive.
pub(crate) fn chain_root(node: &NodeRef) -> Option<NodeRef> {
    match node.header().chain_root() {
        ChainRoot::Own => Some(node.clone()),
        ChainRoot::Of(root) => root.upgrade(),
        ChainRoot::Joined => None,
    }
}

/// Whether an unframed write may still be on its way to `node`: its chain root holds a wave whose
/// epoch has not settled. Framed, the write would show as `node`'s entry (spec §7.2, Framing).
#[cfg_attr(not(any(feature = "test-util", lithia_loom)), allow(dead_code))]
pub(crate) fn wave_under_way(node: &NodeRef) -> bool {
    // The wave's epoch keeps a token open from the write's delivery until the last release it
    // causes has opened its child's entry (spec §11.4 step 6), so no part of the write is missed.
    chain_root(node).is_some_and(|root: NodeRef| {
        root.header()
            .lock_sched()
            .waves()
            .iter()
            .any(|wave: &crate::engine::graph::sched::waves::Wave| wave.under_way().is_some())
    })
}

/// What decides how long a node lives (spec §10.1).
pub(crate) struct Sustainers {
    /// Whether the node still counts towards its scope's live nodes, which only `lithia::testing` reads.
    #[cfg(feature = "test-util")]
    pub(crate) counted: AtomicBool,
    /// Outside handles that anchor the node.
    pub(crate) anchors: AtomicUsize,
    /// Handles that bodies captured; readers for the unread-memo warning.
    pub(crate) captured: AtomicUsize,
    /// Self-reference while support holds the node.
    pub(crate) support: Mutex<Option<NodeRef>>,
    /// Support edges into the node from supported nodes, as a signed count (spec §10.1).
    pub(crate) edges: AtomicU64,
    /// Parents that block the node: scoped or blocked, with no outside handle (spec §10.2); signed.
    pub(crate) blocked: AtomicU64,
    /// `crate::engine::lifetime::support::flags`: whether it is supported and blocks, and its loop marks.
    pub(crate) flags: AtomicU32,
    /// The trial that has claimed the node, for an increment to flag; a leaf lock (spec §10.1).
    pub(crate) trial: Mutex<Option<Arc<crate::engine::lifetime::support::trial::Trial>>>,
    /// Set by `.scoped()`: only the node's own handles support it.
    pub(crate) scoped: AtomicBool,
    /// Whether support holds the node while an anchor reaches it: a top-level node with parents.
    pub(crate) supportable: bool,
    /// Nodes whose bodies may write this node, made when the first registers: a word in every node for a list few
    /// nodes have.
    #[allow(clippy::box_collection)]
    pub(crate) writers: Mutex<Option<Box<Vec<WeakNodeRef>>>>,
}

impl Sustainers {
    /// Appends to `out` the nodes whose bodies may write this node and are alive.
    pub(crate) fn live_writers_into(&self, out: &mut Vec<NodeRef>) {
        if let Some(writers) = self.writers.lock().as_deref() {
            out.extend(writers.iter().filter_map(WeakNodeRef::upgrade));
        }
    }
}

/// A keyed node's identity beyond its policies, a part of its record (spec §10.1, Keyed nodes).
// `pub` where nothing outside the crate can name it: `KeyOption::IdentityPart`, of the macro's surface, names it.
pub struct KeyedIdentity {
    /// The `key` option's value; set at creation, taken only as the node is freed.
    pub(crate) key: Option<Key>,
    /// What a keyed node's body last captured, to compare a reclaiming creation against.
    pub(crate) inputs: Mutex<Option<Inputs>>,
    /// A crate named what it reads of each parent, which a keyed lookup does not compare (spec §7.6, Access).
    pub(crate) reads_given: bool,
    /// The value type, which a reclaiming creation's must match.
    pub(crate) value_type: TypeId,
}

/// What a node created in a run keeps of its creation, inline in every node (spec §7.2, §7.4, §10.1).
pub(crate) struct CreatedInRun {
    /// The node whose run created it.
    pub(crate) creator: Option<NodeId>,
    /// Its lineage, which `writer` names.
    pub(crate) lineage: Option<Arc<Lineage>>,
    /// The node whose run's generation holds this node.
    pub(crate) held_by: Mutex<Option<WeakNodeRef>>,
}

/// What a new node's header is made from; the rest of it starts as every node's does (spec §5).
pub(crate) struct HeaderInit {
    pub(crate) id: NodeId,
    pub(crate) site: &'static Site,
    pub(crate) kind: Kind,
    pub(crate) is_unit: bool,
    pub(crate) shape: Policies,
    pub(crate) stamps: Arc<SubNodeStamps>,
    pub(crate) sub_nodes: Option<Box<SubNodeRecord>>,
    pub(crate) writer: WriterId,
    pub(crate) scope: Arc<Scope>,
    pub(crate) runtime: Option<Handle>,
    pub(crate) created: CreatedInRun,
    /// Its support flags to start with.
    pub(crate) flags: u32,
    pub(crate) supportable: bool,
    pub(crate) warn_first_run: bool,
}

impl<T> HeaderRecord<T> {
    /// A new node's header ending in `parts`: pending unless it is a plain source, anchored once by the handle its
    /// creation returns.
    #[inline]
    pub(crate) fn new(init: HeaderInit, parts: T) -> HeaderRecord<T> {
        let HeaderInit {
            id,
            site,
            kind,
            is_unit,
            shape,
            stamps,
            sub_nodes,
            writer,
            scope,
            runtime,
            created,
            flags,
            supportable,
            warn_first_run,
        }: HeaderInit = init;
        let pending: bool = kind != Kind::Source;
        let first_run: RunId = if kind == Kind::AsyncSource { RunId::FIRST } else { RunId::NONE };
        HeaderRecord {
            id,
            site,
            kind,
            is_unit,
            shape,
            version: Atomic::new(Stamp::NONE),
            stamps,
            sub_nodes,
            phase: AtomicU32::new(if pending { phase::PENDING | phase::STABILIZED_PENDING } else { 0 }),
            error: ArcCell::new(None),
            runs: Atomic::new(first_run),
            write: Mutex::new(()),
            writer,
            scope,
            runtime,
            created,
            undecided: AtomicBool::new(false),
            changes: Mutex::new(None),
            streamed: AtomicBool::new(false),
            lifetime: Sustainers {
                #[cfg(feature = "test-util")]
                counted: AtomicBool::new(true),
                anchors: AtomicUsize::new(1),
                captured: AtomicUsize::new(0),
                support: Mutex::new(None),
                edges: AtomicU64::new(0),
                blocked: AtomicU64::new(0),
                flags: AtomicU32::new(flags),
                trial: Mutex::new(None),
                scoped: AtomicBool::new(false),
                supportable,
                writers: Mutex::new(None),
            },
            diag: crate::engine::diag::DiagState::new(warn_first_run),
            parts,
        }
    }
}

impl Header {
    /// The node's scheduling state's lock.
    #[inline]
    fn sched(&self) -> &Mutex<Sched> {
        self.parts.sched()
    }

    /// Its edges to its parents, if its kind has parents.
    #[inline]
    pub(crate) fn parent_edges(&self) -> Option<&ParentEdges> {
        self.parts.parents()
    }

    /// Its parents, under their lock, if its kind has parents; `None` inside once disposal took them.
    #[inline]
    pub(crate) fn lock_parents(&self) -> Option<MutexGuard<'_, Option<Parents>>> {
        self.parent_edges().map(|edges: &ParentEdges| edges.parents.lock())
    }

    /// Its parents' ids, sorted; empty for a kind without parents.
    #[inline]
    pub(crate) fn parent_ids(&self) -> &[NodeId] {
        self.parent_edges().map_or(&[], |edges: &ParentEdges| &edges.parent_ids)
    }

    /// Where its chain of single parents begins: its own, for a kind without parents (spec §7.2, Framing).
    #[inline]
    pub(crate) fn chain_root(&self) -> &ChainRoot {
        static OWN: ChainRoot = ChainRoot::Own;
        self.parent_edges().map_or(&OWN, |edges: &ParentEdges| &edges.chain_root)
    }

    /// The nodes its body may write; none for a kind whose body writes nothing (spec §7.4).
    #[inline]
    pub(crate) fn targets(&self) -> &[WeakNodeRef] {
        self.parts.write_targets()
    }

    /// Whether its body is synchronous, so its runs may take the fast path (spec §11.4, step 4).
    #[inline]
    pub(crate) fn sync_body(&self) -> bool {
        self.parts.body_is_sync()
    }

    /// An async source block's run id and lease, for that kind alone.
    #[inline]
    pub(crate) fn block(&self) -> Option<&AsyncBlock> {
        self.parts.block()
    }

    /// The runtime its runs and deferred drops go to, if it has one.
    #[inline]
    pub(crate) fn runtime(&self) -> Option<&Handle> {
        self.runtime.as_ref()
    }

    /// The node whose run created it, if a run did.
    #[inline]
    pub(crate) fn creator(&self) -> Option<NodeId> {
        self.created.creator
    }

    /// For a node created in a run, its lineage, which `writer` names.
    #[inline]
    pub(crate) fn lineage(&self) -> Option<&Arc<Lineage>> {
        self.created.lineage.as_ref()
    }

    /// The node whose run's generation holds this node, if one does and it is alive.
    pub(crate) fn holder(&self) -> Option<NodeRef> {
        self.created.held_by.lock().as_ref().and_then(WeakNodeRef::upgrade)
    }

    /// Whether a run's generation holds this node.
    pub(crate) fn is_held(&self) -> bool {
        self.created.held_by.lock().is_some()
    }

    /// Lets the generation `holder` belongs to hold this node, which a run created; `None` lets go of it, and
    /// returns who held it.
    pub(crate) fn hold_in(&self, holder: Option<WeakNodeRef>) -> Option<WeakNodeRef> {
        std::mem::replace(&mut *self.created.held_by.lock(), holder)
    }

    /// Whether its creator has yet to finish deciding it (spec §7.2, Creator order).
    #[inline]
    pub(crate) fn is_undecided(&self) -> bool {
        self.undecided.load(Ordering::SeqCst)
    }

    /// Marks it decided or not by its creator (spec §7.2).
    pub(crate) fn set_undecided(&self, undecided: bool) {
        self.undecided.store(undecided, Ordering::SeqCst);
    }

    /// A keyed node's identity, for a node whose options gave a key (spec §10.1, Keyed nodes).
    #[inline]
    pub(crate) fn keyed_identity(&self) -> Option<&KeyedIdentity> {
        self.parts.keyed()
    }

    /// A keyed node's key.
    #[inline]
    pub(crate) fn key(&self) -> Option<&Key> {
        self.keyed_identity().and_then(|keyed: &KeyedIdentity| keyed.key.as_ref())
    }

    /// Whether a crate named what this keyed node reads of each parent (spec §7.6, Access).
    #[inline]
    pub(crate) fn reads_given(&self) -> bool {
        self.keyed_identity().is_some_and(|keyed: &KeyedIdentity| keyed.reads_given)
    }
}

impl Header {
    pub(crate) fn phase(&self) -> u32 {
        self.phase.load(Ordering::SeqCst)
    }

    pub(crate) fn is_ghost(&self) -> bool {
        self.phase() & phase::GHOST != 0
    }

    /// Sets `set` and clears `clear` in one step, so no reader sees a phase between the two.
    pub(crate) fn transition(&self, set: u32, clear: u32) {
        let update = |bits: u32| Some((bits | set) & !clear);
        let _ = self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, update);
    }

    pub(crate) fn clear_bits(&self, bits: u32) {
        self.phase.fetch_and(!bits, Ordering::SeqCst);
    }

    /// The node's error: its latest failure, until its next success, whatever its state (spec §3.4).
    pub(crate) fn error(&self) -> Option<Arc<Failure>> {
        if self.phase() & phase::ERRORED == 0 {
            return None;
        }
        // A success clearing it between the bit and the record leaves none, as the bit would say.
        self.error.load_full()
    }

    /// Enters `Pending` for a starting run and leaves `Failed` in one step; the error stays until the run
    /// succeeds (spec §3.4).
    pub(crate) fn begin_run(&self) {
        self.transition(phase::PENDING, phase::FAILED);
    }

    /// Lets the `Pending` of a run whose poll left it suspended be stabilized, if it is still pending (spec §7.6).
    pub(crate) fn show_pending(&self) {
        let show = |bits: u32| (bits & phase::PENDING != 0).then_some(bits | phase::STABILIZED_PENDING);
        let _ = self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, show);
    }

    /// Clears `bits` for a success, an item, a run's end or a write, and the error with them unless the node
    /// stays failed (spec §3.4).
    pub(crate) fn succeed(&self, bits: u32) {
        // A `Pending` cleared is no longer stabilized.
        let bits: u32 = if bits & phase::PENDING != 0 { bits | phase::STABILIZED_PENDING } else { bits };
        let was: u32 = self.phase();
        // No error to clear, and a failure, which comes with one, is not cleared here: the bits alone.
        if was & phase::ERRORED == 0 && bits & phase::FAILED == 0 {
            if was & bits != 0 {
                self.clear_bits(bits);
            }
            return;
        }
        // Under the record's lock, so a failure landing meanwhile keeps its record and its bit together.
        self.error.update(|record: &mut Option<Arc<Failure>>| {
            let update = |was: u32| -> Option<u32> {
                let now: u32 = was & !bits;
                Some(if now & phase::FAILED == 0 { now & !phase::ERRORED } else { now })
            };
            let now: u32 = match self.phase.fetch_update(Ordering::SeqCst, Ordering::SeqCst, update) {
                Ok(was) | Err(was) => update(was).unwrap_or(was),
            };
            if now & phase::ERRORED == 0 {
                *record = None;
            }
        });
    }

    /// The lineage its runs' creations descend from: its own, or one under its id for a top-level node.
    pub(crate) fn lineage_root(&self) -> Arc<Lineage> {
        if let Some(lineage) = self.lineage() {
            return lineage.clone();
        }
        let mut guard: SchedGuard<'_> = self.lock_sched();
        guard.creations_mut().root_lineage.get_or_insert_with(|| Lineage::root(self.writer)).clone()
    }

    /// Takes the node's scheduling lock (spec §11.4, step 1).
    pub(crate) fn lock_sched(&self) -> SchedGuard<'_> {
        SchedGuard::new(self.sched().lock())
    }

    /// Records a failure as the node's error and enters `Failed`.
    pub(crate) fn fail(&self, failure: Failure) {
        let failure: Arc<Failure> = Arc::new(failure);
        // The record and its bit change together, under the record's lock (spec §3.4).
        let previous: Option<Arc<Failure>> = self.error.update(|record: &mut Option<Arc<Failure>>| {
            self.transition(phase::FAILED | phase::ERRORED, phase::PENDING | phase::STABILIZED_PENDING);
            record.replace(failure)
        });
        drop(previous);
    }

    /// Its outputs, empty unless it is a host-node (spec §3.7, §7.6).
    #[inline]
    pub(crate) fn outputs(&self) -> &[std::sync::Arc<dyn crate::engine::graph::outputs::AnyOutput>] {
        match self.sub_nodes.as_deref() {
            Some(sub_nodes) => &sub_nodes.outputs,
            None => &[],
        }
    }

    /// Its version, or the newest stamp its state or error took if that is newer: what a release of every change
    /// it stabilized carries (spec §7.6).
    pub(crate) fn changed_or_stabilized(&self) -> Stamp {
        self.version.load(Ordering::SeqCst).max(self.stamps.stabilized_stamp())
    }

    /// Index of `parent` in this node's parent list.
    pub(crate) fn parent_index(&self, parent: NodeId) -> Option<usize> {
        self.parent_ids().binary_search(&parent).ok()
    }

    /// Strong references to the live children, pruning freed ones.
    pub(crate) fn subscribers(&self) -> Children {
        let children: Children = self.lock_sched().children();
        children
    }

    /// Removes a freed or disposed child from the subscriber list; whether it was the last one.
    pub(crate) fn unsubscribe(&self, child: NodeId) -> bool {
        let mut guard: SchedGuard<'_> = self.lock_sched();
        guard.subscribers.remove(child) && guard.subscribers.is_empty()
    }

    /// Notifies `changes()` streams of a new value.
    pub(crate) fn notify_changes(&self) {
        // A stream sets this, then fences, then reads the value; a write takes the cell (a word's count by
        // a SeqCst exchange, any other value's lock) before this SeqCst load. Either that read sees the
        // change or this load sees the stream: a word is read without a lock, so release and acquire alone
        // would let both miss.
        if !self.streamed.load(Ordering::SeqCst) {
            return;
        }
        if let Some(sender) = self.changes.lock().as_ref() {
            sender.send_modify(|seq: &mut ChangeSeq| *seq = seq.wrapping_add(1));
        }
    }
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use crate::api::handle::SourceHandle;
    use crate::engine::fixtures::{SITE, source};

    /// Puts `header` in the phase `bits`, with an error record if `record`.
    fn put(header: &Header, bits: u32, record: bool) {
        header.phase.store(bits, Ordering::SeqCst);
        header.error.update(|slot: &mut Option<Arc<Failure>>| {
            *slot = record.then(|| Arc::new(Failure::new("probe", SITE)));
        });
    }

    /// The phase and whether it holds an error record.
    fn seen(header: &Header) -> (u32, bool) {
        (header.phase(), header.error.load_full().is_some())
    }

    use phase::{ERRORED, FAILED, GHOST, PENDING, STABILIZED_PENDING};

    #[test]
    fn an_error_shows_only_while_its_bit_is_set() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let header: &Header = erased.header();
        // The bit and the record each decide, and the bit decides first.
        for (bits, record, shown) in [
            (0, false, false),
            (0, true, false),
            (PENDING, true, false),
            (ERRORED, false, false),
            (ERRORED, true, true),
            (ERRORED | FAILED, true, true),
            (ERRORED | PENDING, true, true),
        ] {
            put(header, bits, record);
            assert_eq!(header.error().is_some(), shown, "phase {bits}, record {record}");
        }
        put(header, 0, false);
    }

    #[test]
    fn a_suspended_run_shows_pending_only_while_it_is_pending() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let header: &Header = erased.header();
        for (was, then) in
            [(0, 0), (PENDING, PENDING | STABILIZED_PENDING), (FAILED | ERRORED, FAILED | ERRORED), (GHOST, GHOST)]
        {
            put(header, was, false);
            header.show_pending();
            assert_eq!(header.phase(), then, "from phase {was}");
        }
        put(header, 0, false);
    }

    #[test]
    fn succeeding_clears_its_bits_and_the_error_unless_the_node_stays_failed() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let header: &Header = erased.header();
        let shown: u32 = PENDING | STABILIZED_PENDING;
        // (phase before, error record before, bits cleared, phase after, error record after)
        let cases: [(u32, bool, u32, u32, bool); 13] = [
            // A pending that was shown is cleared with its show, and a shown one alone is kept.
            (shown, false, PENDING, 0, false),
            (shown, false, FAILED, shown, false),
            (PENDING, false, PENDING, 0, false),
            (GHOST | shown, false, PENDING, GHOST, false),
            // A bit that is not set changes nothing, and nor does one that is not asked for.
            (0, false, PENDING, 0, false),
            (GHOST, false, PENDING | FAILED, GHOST, false),
            // A failed node with an error: cleared with its failure, the error goes with it.
            (FAILED | ERRORED, true, FAILED, 0, false),
            (FAILED | ERRORED | PENDING, true, PENDING | FAILED, 0, false),
            // A failure the bits leave stays, with its error.
            (FAILED | ERRORED, true, PENDING, FAILED | ERRORED, true),
            (FAILED | ERRORED | shown, true, PENDING, FAILED | ERRORED, true),
            // An error without a failure (a failed node that ran again) goes at the next success.
            (ERRORED, true, PENDING, 0, false),
            (ERRORED | GHOST, true, PENDING | FAILED, GHOST, false),
            (ERRORED | PENDING, true, FAILED, PENDING, false),
        ];
        for (before, record, bits, after, kept) in cases {
            put(header, before, record);
            header.succeed(bits);
            assert_eq!(seen(header), (after, kept), "phase {before} (record {record}) after clearing {bits}");
        }
        put(header, 0, false);
    }

    #[test]
    fn failing_sets_the_failure_and_the_error_and_ends_the_pending() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let header: &Header = erased.header();
        for before in [0, PENDING | STABILIZED_PENDING, PENDING, GHOST | PENDING] {
            put(header, before, false);
            header.fail(Failure::new("first", SITE));
            assert_eq!(seen(header), ((before & GHOST) | FAILED | ERRORED, true), "from phase {before}");
            header.fail(Failure::new("second", SITE));
            assert_eq!(header.error().map(|failure: Arc<Failure>| failure.message.clone()).as_deref(), Some("second"));
        }
        put(header, 0, false);
    }

    #[test]
    fn a_node_tells_the_newer_of_its_version_and_its_told_stamps() {
        let node: SourceHandle<u32> = source();
        let erased: NodeRef = node.node.erased();
        let header: &Header = erased.header();
        let before: Stamp = header.changed_or_stabilized();
        let newer: Stamp = crate::engine::graph::ids::stamp();
        header.version.store(newer, Ordering::SeqCst);
        assert_eq!(header.changed_or_stabilized(), newer);
        assert!(header.changed_or_stabilized() > before);
        header.version.store(before, Ordering::SeqCst);
    }
}
