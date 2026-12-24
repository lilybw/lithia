// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `lithia::testing::settled` follows beyond a node's subscribers: the nodes its runs created,
//! and those they wrote or reflowed without an edge (spec §11.3). Without `test-util`, nothing.

#[cfg(feature = "test-util")]
use std::collections::HashMap;
#[cfg(feature = "test-util")]
use std::sync::Arc;

use crate::engine::graph::node::NodeRef;
#[cfg(feature = "test-util")]
use crate::engine::graph::node::WeakNodeRef;

/// A node's trace, kept under its scheduling lock and held weakly; allocated on first use, so a
/// node that never creates or writes without an edge carries one pointer, and without `test-util` none.
pub(crate) struct Trace(#[cfg(feature = "test-util")] Option<Box<Lists>>);

#[cfg(feature = "test-util")]
struct Lists {
    created: Vec<WeakNodeRef>,
    /// Length of `created` after its last prune; it is pruned again once twice as long.
    created_floor: usize,
    /// The nodes written, by address; a dead node's entry is taken by whatever node comes to have its address.
    wrote: HashMap<usize, WeakNodeRef>,
    /// Length of `wrote` after its last prune, as `created_floor` is of `created`.
    wrote_floor: usize,
}

impl Trace {
    pub(crate) const fn new() -> Trace {
        Trace(
            #[cfg(feature = "test-util")]
            None,
        )
    }

    /// The live nodes traced, for `settled` to follow.
    #[cfg(feature = "test-util")]
    pub(crate) fn reached(&self) -> Vec<NodeRef> {
        match &self.0 {
            Some(lists) => lists.created.iter().chain(lists.wrote.values()).filter_map(WeakNodeRef::upgrade).collect(),
            None => Vec::new(),
        }
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        #[cfg(feature = "test-util")]
        {
            self.0 = None;
        }
    }

    #[cfg(feature = "test-util")]
    fn lists(&mut self) -> &mut Lists {
        self.0.get_or_insert_with(|| {
            Box::new(Lists { created: Vec::new(), created_floor: 0, wrote: HashMap::new(), wrote_floor: 0 })
        })
    }
}

/// Traces a node created by a run; pruned once doubled since the last prune, so a run creating many nodes stays linear.
#[inline]
#[cfg_attr(not(feature = "test-util"), allow(unused_variables))]
pub(crate) fn note_created(trace: &mut Trace, node: &NodeRef) {
    #[cfg(feature = "test-util")]
    {
        let lists: &mut Lists = trace.lists();
        if lists.created.len() >= 2 * lists.created_floor.max(8) {
            lists.created.retain(|weak: &WeakNodeRef| weak.strong_count() > 0);
            lists.created_floor = lists.created.len();
        }
        lists.created.push(Arc::downgrade(node));
    }
}

/// Traces a node a run wrote or reflowed without an edge, once; pruned as `note_created` prunes, so a run writing
/// many nodes stays linear.
#[cfg(feature = "test-util")]
pub(crate) fn note_wrote(trace: &mut Trace, node: &NodeRef) {
    let lists: &mut Lists = trace.lists();
    let address: usize = Arc::as_ptr(node).cast::<()>().addr();
    #[cfg(all(test, not(lithia_loom)))]
    tests::visit();
    if let Some(known) = lists.wrote.get_mut(&address) {
        if known.strong_count() == 0 {
            *known = Arc::downgrade(node);
        }
        return;
    }
    if lists.wrote.len() >= 2 * lists.wrote_floor.max(8) {
        lists.wrote.retain(|_: &usize, weak: &mut WeakNodeRef| {
            #[cfg(all(test, not(lithia_loom)))]
            tests::visit();
            weak.strong_count() > 0
        });
        lists.wrote_floor = lists.wrote.len();
    }
    lists.wrote.insert(address, Arc::downgrade(node));
}

#[cfg(all(test, feature = "test-util", not(lithia_loom)))]
mod tests {
    use std::cell::Cell;

    use super::{Trace, note_wrote};
    use crate::api::handle::SourceHandle;
    use crate::api::options::{Options, Policies};
    use crate::api::site::{Site, SupportHeldCounter};
    use crate::engine::graph::node::NodeRef;
    use crate::expand::options::DefaultComparator;

    std::thread_local! {
        /// The entries of a trace's lists this thread has looked at.
        static VISITED: Cell<usize> = const { Cell::new(0) };
    }

    /// Counts an entry looked at.
    pub(super) fn visit() {
        VISITED.with(|visited: &Cell<usize>| visited.set(visited.get() + 1));
    }

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SupportHeldCounter = SupportHeldCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "node", "", "", &HELD);

    #[test]
    fn a_run_writing_many_nodes_looks_at_each_a_few_times() {
        let nodes: Vec<SourceHandle<u32>> = (0..2_000)
            .map(|_| {
                crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None)
            })
            .collect();
        let mut trace: Trace = Trace::new();
        VISITED.with(|visited: &Cell<usize>| visited.set(0));
        for node in &nodes {
            note_wrote(&mut trace, &node.node.erased());
        }
        // Written again, each is found at once.
        for node in &nodes {
            note_wrote(&mut trace, &node.node.erased());
        }
        let visited: usize = VISITED.with(Cell::get);
        assert!(visited <= 8 * nodes.len(), "{visited} entries looked at for {} nodes", nodes.len());
        let reached: Vec<NodeRef> = trace.reached();
        assert_eq!(reached.len(), nodes.len(), "each node is traced once");
    }
}
