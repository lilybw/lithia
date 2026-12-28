// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What decides how long a node lives (spec §10.1), and what one created in a run keeps of its creation (§7.2, §7.4).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lineage::Lineage;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::lifetime::support::trial::Trial;
use crate::engine::sync::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Mutex};

/// What decides how long a node lives (spec §10.1).
pub(crate) struct Lifetime {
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
    pub(crate) support_edges: AtomicU64,
    /// Parents that block the node: scoped or blocked, with no outside handle (spec §10.2); signed.
    pub(crate) blocking_parents: AtomicU64,
    /// `crate::engine::lifetime::support::flags`: whether it is supported and blocks, and its loop marks.
    pub(crate) support_flags: AtomicU32,
    /// The trial that has claimed the node, for an increment to flag; a leaf lock (spec §10.1).
    pub(crate) trial: Mutex<Option<Arc<Trial>>>,
    /// Set by `.scoped()`: only the node's own handles support it.
    pub(crate) scoped: AtomicBool,
    /// Whether support holds the node while an anchor reaches it: a top-level node with parents.
    pub(crate) supportable: bool,
    /// Nodes whose bodies may write this node, made when the first registers: a word in every node for a list few
    /// nodes have.
    #[allow(clippy::box_collection)]
    pub(crate) writing_nodes: Mutex<Option<Box<Vec<WeakNodeRef>>>>,
    /// What a node created in a run keeps of its creation; empty for a node no run created (spec §7.2, §7.4).
    pub(crate) created: CreatedInRun,
    /// A node its creator has yet to finish deciding: being let go of, in the holdover, or being
    /// reclaimed until its refresh is done (spec §7.2, Creator order).
    pub(crate) undecided: AtomicBool,
}

/// What an output counts of its own towards the lives of its readers; the output lives with its host-node (spec §10.2).
#[derive(Default)]
pub(crate) struct OutputLifetime {
    /// Outside handles that anchor the host-node through this output.
    pub(crate) anchors: AtomicUsize,
    /// Set by `.scoped()`: its readers stop once no outside handle holds it.
    pub(crate) scoped: AtomicBool,
    /// Whether it blocks its readers, scoped with no outside handle; changed under the host-node's scheduling lock.
    pub(crate) blocks: AtomicBool,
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
    pub(crate) fn new(created: CreatedInRun, flags: u32, supportable: bool) -> Lifetime {
        Lifetime {
            #[cfg(feature = "test-util")]
            counted: AtomicBool::new(true),
            anchors: AtomicUsize::new(1),
            captured: AtomicUsize::new(0),
            support: Mutex::new(None),
            support_edges: AtomicU64::new(0),
            blocking_parents: AtomicU64::new(0),
            support_flags: AtomicU32::new(flags),
            trial: Mutex::new(None),
            scoped: AtomicBool::new(false),
            supportable,
            writing_nodes: Mutex::new(None),
            created,
            undecided: AtomicBool::new(false),
        }
    }

    /// Appends to `out` the nodes whose bodies may write this node and are alive.
    pub(crate) fn live_writers_into(&self, out: &mut Vec<NodeRef>) {
        if let Some(writers) = self.writing_nodes.lock().as_deref() {
            out.extend(writers.iter().filter_map(WeakNodeRef::upgrade));
        }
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
}
