// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What decides how long a node lives (spec §10.1), and what one created in a run keeps of its creation (§7.2, §7.4).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::sync::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Mutex};

/// What decides how long a node lives (spec §10.1).
pub(crate) struct Lifetime {
    /// Whether the node still counts towards its scope's live nodes, which only `lithia::testing` reads.
    #[cfg(feature = "test-util")]
    pub(crate) counted: AtomicBool,
    /// Outside handles that anchor the node.
    pub(crate) anchors: AtomicUsize,
    /// Handles that bodies captured, which reach the node.
    pub(crate) captured: AtomicUsize,
    /// Self-reference while support holds the node.
    pub(crate) support: Mutex<Option<NodeRef>>,
    /// Support edges into the node from supported nodes, as a signed count (spec §10.1).
    pub(crate) support_edges: AtomicU64,
    /// The edges into it of readers that are held, by a handle or through a reader of theirs (spec §10.2).
    pub(crate) held_readers: AtomicU64,
    /// Parents that block the node, having ended: scoped or blocked (spec §10.2); signed.
    pub(crate) blocking_parents: AtomicU64,
    /// `crate::engine::lifetime::support::flags`: whether it is supported and blocks.
    pub(crate) support_flags: AtomicU32,
    /// Set by `.scoped()`: only handles hold it, its own and those of its readers.
    pub(crate) scoped: AtomicBool,
    /// Whether support may hold the node: it has a body, and is no node a run made that its maker holds or replaced.
    /// Set for good, under the maker's scheduling lock, as its maker leaves it behind (spec §10.1).
    pub(crate) supportable: AtomicBool,
    /// Nodes whose bodies may write this node, made when the first registers: a word in every node for what few nodes
    /// have.
    pub(crate) writing_nodes: Mutex<Option<Box<WritingNodes>>>,
    /// What a node created in a run keeps of its creation; empty for a node no run created (spec §7.2, §7.4).
    pub(crate) created: CreatedInRun,
    /// A node its creator has yet to finish deciding: being let go of, in the holdover, or being
    /// reclaimed until its refresh is done (spec §7.2, Creator order).
    pub(crate) undecided: AtomicBool,
    /// Loads of the node that are being polled: it isn't at rest before what each gave is delivered.
    pub(crate) loads_landing: AtomicU32,
    /// Whether it can change no more, set for good under its scheduling lock (spec §10.5).
    pub(crate) constant: AtomicBool,
}

/// The nodes whose bodies may write a node.
#[derive(Default)]
pub(crate) struct WritingNodes {
    pub(crate) nodes: Vec<WeakNodeRef>,
    /// How many support it: of its support edges, those a disposed node still has (spec §10.4).
    pub(crate) supporting: i64,
}

/// What an output counts of its own towards the lives of its readers, beside what its host-node does (spec §10.2).
#[derive(Default)]
pub(crate) struct OutputLifetime {
    /// Outside handles that anchor the host-node through this output, or once that is disposed, the output alone.
    pub(crate) anchors: AtomicUsize,
    /// The edges into it of readers that are held, which its host-node counts too.
    pub(crate) held_readers: AtomicU64,
    /// Set by `.scoped()`: it ends, and its readers with it, once neither a handle nor a held reader has it.
    pub(crate) scoped: AtomicBool,
    /// Whether it blocks its readers, scoped and over, for good; changed under the host-node's scheduling lock.
    pub(crate) blocks: AtomicBool,
    /// Whether it supports its readers on its own, its host-node disposed and an outside handle left; changed under the
    /// host-node's scheduling lock.
    pub(crate) supports: AtomicBool,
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

impl Lifetime {
    /// A new node's, anchored once by the handle its creation returns, with the support flags `flags`.
    #[inline]
    pub(crate) fn new(created: CreatedInRun, flags: u32) -> Lifetime {
        Lifetime {
            #[cfg(feature = "test-util")]
            counted: AtomicBool::new(true),
            anchors: AtomicUsize::new(1),
            captured: AtomicUsize::new(0),
            support: Mutex::new(None),
            support_edges: AtomicU64::new(0),
            held_readers: AtomicU64::new(0),
            blocking_parents: AtomicU64::new(0),
            support_flags: AtomicU32::new(flags),
            scoped: AtomicBool::new(false),
            supportable: AtomicBool::new(false),
            writing_nodes: Mutex::new(None),
            created,
            undecided: AtomicBool::new(false),
            loads_landing: AtomicU32::new(0),
            constant: AtomicBool::new(false),
        }
    }

    /// Whether a handle holds the node, its own or that of a node that reads it, directly or through others.
    pub(crate) fn is_held_by_handles(&self) -> bool {
        self.anchors.load(Ordering::SeqCst) > 0 || self.held_readers.load(Ordering::SeqCst) > 0
    }

    /// Whether handles alone keep the node: it is scoped, or its maker's next run replaced it (spec §10.1, §10.2).
    pub(crate) fn lives_by_handles_alone(&self) -> bool {
        self.scoped.load(Ordering::SeqCst) || !(self.is_supportable() || self.is_held())
    }

    /// How many of the node's support edges come from the nodes that may write it.
    pub(crate) fn supporting_writers(&self) -> i64 {
        self.writing_nodes.lock().as_deref().map_or(0, |writers: &WritingNodes| writers.supporting)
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

    /// Whether support may hold the node.
    #[inline]
    pub(crate) fn is_supportable(&self) -> bool {
        self.supportable.load(Ordering::SeqCst)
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
}
