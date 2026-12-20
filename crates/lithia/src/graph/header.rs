// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node's header: its identity, shape and the state every value type shares (spec §5).

use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::sync::{ArcCell, AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Mutex};
use tokio::runtime::Handle;

#[allow(unused_imports)]
use super::node::*;
use crate::expand::capture::SharedLease;
use crate::expand::keyed::{Inputs, Key};
use crate::graph::epoch::Scope;
use crate::graph::ids::{Atomic, NodeId, RunId, Stamp, WriterId};
use crate::graph::lineage::Lineage;
use crate::options::Shape;
use crate::options::disposed::Ghost;
use crate::{Failure, Site, State};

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

/// Type-independent part of a node.
pub(crate) struct Header {
    pub(crate) id: NodeId,
    pub(crate) site: &'static Site,
    pub(crate) creator: Option<NodeId>,
    pub(crate) kind: Kind,
    /// Whether the value type is `()`: the node is an effect.
    pub(crate) is_unit: bool,
    /// The value type, for reclaiming a keyed node.
    pub(crate) value_type: TypeId,
    /// The options that shape its behaviour; part of a keyed node's identity.
    pub(crate) shape: Shape,
    pub(crate) version: Atomic<Stamp>,
    pub(crate) phase: AtomicU32,
    /// Its latest failure, held until its next success, whatever its state; changed only under its lock, with
    /// the `ERRORED` bit (spec §3.4).
    pub(crate) error: ArcCell<Failure>,
    /// Id of the current run; stale items are discarded.
    pub(crate) runs: Atomic<RunId>,
    /// The run id an async source block may run under; a write or a new block moves `runs` past it.
    pub(crate) block_run: Atomic<RunId>,
    /// Serializes writers; never poisons.
    pub(crate) write: Mutex<()>,
    /// The node's scheduling lock (spec §11.4 step 1).
    pub(crate) sched: Mutex<Sched>,
    /// Strong references to the parents; taken on disposal.
    pub(crate) parents: Mutex<Option<Parents>>,
    /// Parent ids, sorted; a parent's index is its position here.
    pub(crate) parent_ids: Box<[NodeId]>,
    /// Its sub-nodes and the sub-nodes it reads of its parents, if it has or reads fewer than all of any,
    /// and a host-node's outputs; `version` is the newest of its change stamps (spec §3.7, §7.6).
    pub(crate) sub_nodes: Option<Box<crate::graph::sub_nodes::SubNodes>>,
    /// Nodes this node's body may write.
    pub(crate) targets: Box<[WeakNodeRef]>,
    /// The identity it writes under in writer sets: its id, or for a node created in a run, its
    /// lineage, which the same creation in the creator's next run shares (spec §7.4).
    pub(crate) writer: WriterId,
    /// For a node created in a run, its lineage, which `writer` names.
    pub(crate) lineage: Option<Arc<Lineage>>,
    pub(crate) runtime: Option<Handle>,
    /// Whether its body is synchronous, so its runs may take the fast path (spec §11.4, step 4).
    pub(crate) sync_body: bool,
    /// Whether its runs proved heavy on the fast path, so a step spreads them at once (spec §11.4, step 4).
    pub(crate) heavy: crate::exec::fast_path::Heavy,
    pub(crate) scope: Arc<Scope>,
    /// The `changes()` channel, made by the first stream.
    pub(crate) changes: Mutex<Option<ChangeSender>>,
    /// Set once a change stream exists, so a change on a node without one takes no lock.
    pub(crate) streamed: AtomicBool,
    /// How long it lives: anchors, support, its generation and lease (spec §10.1).
    pub(crate) lifetime: Lifetime,
    /// A keyed node's key and inputs (spec §10.1, Keyed nodes).
    pub(crate) keyed: KeyedState,
    /// What its diagnostics track (spec §12).
    pub(crate) diag: crate::diag::DiagState,
    /// Where its chain of single parents begins; fixed, as its parents are.
    pub(crate) chain_root: ChainRoot,
}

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
            [parent] if !whole => match &parent.header().chain_root {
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
    match &node.header().chain_root {
        ChainRoot::Own => Some(node.clone()),
        ChainRoot::Of(root) => root.upgrade(),
        ChainRoot::Joined => None,
    }
}

/// Whether an unframed write may still be on its way to `node`: its chain root holds a wave whose
/// epoch has not settled. Framed, the write would show as `node`'s entry (spec §7.2, Framing).
pub(crate) fn wave_under_way(node: &NodeRef) -> bool {
    // The wave's epoch keeps a token open from the write's delivery until the last release it
    // causes has opened its child's entry (spec §11.4 step 6), so no part of the write is missed.
    chain_root(node).is_some_and(|root: NodeRef| {
        root.header().lock_sched().waves.iter().any(|wave: &super::sched::Wave| wave.under_way().is_some())
    })
}

/// What decides how long a node lives (spec §10.1).
pub(crate) struct Lifetime {
    /// Whether the node still counts towards its scope's live nodes.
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
    /// `crate::lifetime::support::flags`: whether it is supported and blocks, and its loop marks.
    pub(crate) flags: AtomicU32,
    /// The trial that has claimed the node, for an increment to flag; a leaf lock (spec §10.1).
    pub(crate) trial: Mutex<Option<Arc<crate::lifetime::support::Trial>>>,
    /// Set by `.scoped()`: only the node's own handles support it.
    pub(crate) scoped: AtomicBool,
    /// Whether support holds the node while an anchor reaches it: a top-level node with parents.
    pub(crate) supportable: bool,
    /// The node whose run's generation holds this node.
    pub(crate) held_by: Mutex<Option<WeakNodeRef>>,
    /// Nodes whose bodies may write this node.
    pub(crate) writers: Mutex<Vec<WeakNodeRef>>,
    /// The lease of an async source block's `move` captures, ended once the block stops for good.
    pub(crate) lease: Mutex<Option<SharedLease>>,
}

/// A keyed node's identity beyond its shape, and the state its creator decides it by.
pub(crate) struct KeyedState {
    /// The `key` option's value; set at creation, never changed.
    pub(crate) key: Option<Key>,
    /// What a keyed node's body last captured, to compare a reclaiming creation against.
    pub(crate) inputs: Mutex<Option<Inputs>>,
    /// A node its creator has yet to finish deciding: being let go of, in the holdover, or being
    /// reclaimed until its refresh is done (spec §7.2, Creator order).
    pub(crate) undecided: AtomicBool,
    /// A crate named what it reads of each parent, which a keyed lookup does not compare (spec §7.6, Access).
    pub(crate) reads_given: bool,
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

    /// The node's state as its children were last told it, which its readers see: never one it passes through
    /// untold, such as a synchronous run's `Pending`; a ghost shows what its `disposed` option names (spec §3.4, §5.3).
    pub(crate) fn state(&self) -> State {
        use crate::graph::sub_nodes::Told;
        if let Some(versions) = self.sub_node_stamps() {
            return match versions.last_told_kind() {
                Told::PENDING => State::Pending,
                Told::FAILED => State::Failed,
                Told::GHOST => State::Ghost,
                _ => State::Ready,
            };
        }
        let bits: u32 = self.phase();
        if bits & phase::GHOST != 0 {
            match self.shape.disposed.0 {
                Ghost::Fail => State::Ghost,
                Ghost::Mask => State::Ready,
                Ghost::Pend => State::Pending,
            }
        } else if bits & phase::FAILED != 0 {
            State::Failed
        } else if bits & phase::PENDING != 0 {
            State::Pending
        } else {
            State::Ready
        }
    }

    /// The error its children were last told, which its readers see (spec §3.4, §7.6).
    pub(crate) fn told_error(&self) -> Option<Arc<Failure>> {
        match self.sub_node_stamps() {
            Some(versions) => versions.last_told_error(),
            None => self.error(),
        }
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

    /// Clears `bits` for a success, an item, a run's end or a write, and the error with them unless the node
    /// stays failed (spec §3.4).
    pub(crate) fn succeed(&self, bits: u32) {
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
        if let Some(lineage) = &self.lineage {
            return lineage.clone();
        }
        let mut guard: SchedGuard<'_> = self.lock_sched();
        guard.root_lineage.get_or_insert_with(|| Lineage::root(self.writer)).clone()
    }

    /// Takes the node's scheduling lock (spec §11.4, step 1).
    pub(crate) fn lock_sched(&self) -> SchedGuard<'_> {
        SchedGuard::new(self.sched.lock())
    }

    /// Records a failure as the node's error and enters `Failed`.
    pub(crate) fn fail(&self, failure: Failure) {
        let failure: Arc<Failure> = Arc::new(failure);
        // The record and its bit change together, under the record's lock (spec §3.4).
        let previous: Option<Arc<Failure>> = self.error.update(|record: &mut Option<Arc<Failure>>| {
            self.transition(phase::FAILED | phase::ERRORED, phase::PENDING);
            record.replace(failure)
        });
        drop(previous);
    }

    /// Its outputs, empty unless it is a host-node (spec §3.7, §7.6).
    #[inline]
    pub(crate) fn outputs(&self) -> &[std::sync::Arc<dyn crate::graph::outputs::AnyOutput>] {
        match self.sub_nodes.as_deref() {
            Some(sub_nodes) => &sub_nodes.outputs,
            None => &[],
        }
    }

    /// Its change stamps and its state and error stamps (spec §7.6); every node has them.
    pub(crate) fn sub_node_stamps(&self) -> Option<&crate::graph::sub_nodes::SubNodeStamps> {
        self.sub_nodes
            .as_deref()
            .and_then(|sub_nodes: &crate::graph::sub_nodes::SubNodes| sub_nodes.versions.as_deref())
    }

    /// Its version, or the newest stamp its state or error took if that is newer: what a release of every change
    /// it told carries (spec §7.6).
    pub(crate) fn changed_or_told(&self) -> Stamp {
        let version: Stamp = self.version.load(Ordering::SeqCst);
        self.sub_node_stamps()
            .map_or(version, |versions: &crate::graph::sub_nodes::SubNodeStamps| version.max(versions.told_stamp()))
    }

    /// For a node about to release its children: moves the state stamp or the error stamp where its state or error
    /// changed since it last told them; the stamp to raise the release's carry to, or none (spec §7.6).
    #[inline(always)]
    pub(crate) fn tell(&self, pending: impl FnOnce() -> bool) -> Stamp {
        match self.sub_node_stamps() {
            Some(versions) => {
                let pending: bool = pending();
                let bits: u32 = self.phase();
                // A state of the kind last told, with no error now or then, is tested without the lock.
                if versions.told_already(self.told_kind(bits, pending), bits & phase::ERRORED != 0) {
                    Stamp::NONE
                } else {
                    self.tell_state(versions, pending)
                }
            }
            None => Stamp::NONE,
        }
    }

    /// Tells the state and error read under the told lock: one read before another tell's change and recorded
    /// after it would leave the children told what the node no longer holds (spec §11.4 step 1).
    #[inline(never)]
    fn tell_state(&self, versions: &crate::graph::sub_nodes::SubNodeStamps, pending: bool) -> Stamp {
        use crate::graph::sub_nodes::Told;
        versions.tell(|| Told { kind: self.told_kind(self.phase(), pending), error: self.error() })
    }

    /// The kind of state its children are told, from the phase `bits`; `pending` if a `PENDING` bit is not a run's
    /// passing one.
    #[inline(always)]
    fn told_kind(&self, bits: u32, pending: bool) -> u8 {
        use crate::graph::sub_nodes::Told;
        if bits & phase::GHOST != 0 {
            match self.shape.disposed.0 {
                Ghost::Fail => Told::GHOST,
                Ghost::Mask => Told::READY,
                Ghost::Pend => Told::PENDING,
            }
        } else if bits & phase::FAILED != 0 {
            Told::FAILED
        } else if pending && bits & phase::PENDING != 0 {
            Told::PENDING
        } else {
            Told::READY
        }
    }

    /// Index of `parent` in this node's parent list.
    pub(crate) fn parent_index(&self, parent: NodeId) -> Option<usize> {
        self.parent_ids.binary_search(&parent).ok()
    }

    /// Strong references to the live children, pruning freed ones.
    pub(crate) fn subscribers(&self) -> Children {
        let children: Children = self.lock_sched().children();
        children
    }

    /// Removes a freed or disposed child from the subscriber list; the last one leaving may leave
    /// a memo unread (spec §12).
    pub(crate) fn unsubscribe(&self, child: NodeId) {
        let mut guard: SchedGuard<'_> = self.lock_sched();
        let last: bool = guard.subscribers.remove(child) && guard.subscribers.is_empty();
        drop(guard);
        if last {
            crate::lifetime::support::check_unread(self);
        }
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
