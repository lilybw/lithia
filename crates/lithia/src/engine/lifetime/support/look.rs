// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The look for a handle that holds a node or an output which lives by handles alone: its own, or that of a node that reads
//! it, directly or through others (spec §10.2). To whoever takes a handle it is one step (spec §11.4 step 1).

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::lifetime::Lifetime;
use crate::engine::graph::node::NodeRef;
use crate::engine::lifetime::support::counts::flags_of;
use crate::engine::lifetime::support::flags::LOOKED_THROUGH;
use crate::engine::sync::{AtomicUsize, Mutex, MutexGuard, seq_cst_handshake};

// Taken with no scheduling lock held.
#[cfg(not(lithia_loom))]
static ONE_LOOK_AT_A_TIME: Mutex<()> = Mutex::new(());
#[cfg(lithia_loom)]
loom::lazy_static! {
    static ref ONE_LOOK_AT_A_TIME: Mutex<()> = Mutex::new(());
}

/// The one look under way, until what it was for is decided: a handle that meets a mark of it waits for that.
pub(super) struct Look {
    _only_one: MutexGuard<'static, ()>,
    /// The readers it met, which drop once the next may begin: one freed here settles others.
    met: Vec<NodeRef>,
}

impl Look {
    /// Waits for the one under way.
    pub(super) fn begin() -> Look {
        Look { _only_one: ONE_LOOK_AT_A_TIME.lock(), met: Vec::new() }
    }

    /// Whether a handle holds `node`, or its output at `output`. Each node is marked before its handles are counted, so one
    /// that comes later waits; whoever moves from one node to another has the first until then, and is found there.
    pub(super) fn finds_a_handle(&mut self, node: &NodeRef, output: Option<u32>) -> bool {
        mark(node.lifetime());
        let own: &AtomicUsize = match output {
            None => &node.lifetime().anchors,
            Some(index) => &node.outputs()[index as usize].lifetime().anchors,
        };
        if own.load(Ordering::SeqCst) > 0 {
            return true;
        }
        let reads = |sub_node: SubNode| output.is_none() || node.output_of(sub_node) == output;
        self.met = node.scheduling().lock().readers_where(reads);
        let mut seen: BTreeSet<NodeId> = BTreeSet::new();
        let mut next: usize = 0;
        while let Some(reader) = self.met.get(next).cloned() {
            next += 1;
            if !seen.insert(reader.identity().id) {
                continue;
            }
            mark(reader.lifetime());
            if reader.runs_no_more() {
                continue;
            }
            if reader.lifetime().anchors.load(Ordering::SeqCst) > 0 {
                return true;
            }
            self.met.extend(reader.scheduling().lock().readers_where(|_: SubNode| true));
        }
        false
    }
}

/// Has a handle on `lifetime`'s node that comes from here on wait for the look.
fn mark(lifetime: &Lifetime) {
    lifetime.support_flags.fetch_or(LOOKED_THROUGH, Ordering::SeqCst);
    seq_cst_handshake();
}

/// Whether a look went through the node, for one above it that may live through it.
pub(super) fn is_marked(lifetime: &Lifetime) -> bool {
    seq_cst_handshake();
    flags_of(lifetime) & LOOKED_THROUGH != 0
}

/// Waits for a look that went through one of `parents`, whose new reader has a handle that it may not have found.
pub(crate) fn wait_for_one_through(parents: &[&NodeRef]) {
    if parents.iter().any(|parent: &&NodeRef| is_marked(parent.lifetime())) {
        drop(Look::begin());
    }
}

/// Clears the mark of a node that holds its parents through its handles no more: whoever clears it settles them, whose list it
/// took before, as one above may have lived by it alone.
pub(super) fn forget(lifetime: &Lifetime) {
    let _look: Look = Look::begin();
    lifetime.support_flags.fetch_and(!LOOKED_THROUGH, Ordering::SeqCst);
}
