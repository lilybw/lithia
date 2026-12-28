// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The run tasks that hold a node, a load's task counted as one, for `lithia::testing::settled` to wait for (spec §10.1,
//! §11.3). Without `test-util`, nothing; nor in loom models, which see no drop of a reference.
#![allow(clippy::disallowed_types, reason = "compiled out of loom's models")]

use crate::engine::graph::node::{NodeRef, WeakNodeRef};

#[cfg(all(any(feature = "test-util", test), not(lithia_loom)))]
use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};

/// How many tasks of its runs and loads hold a node, made for the first and apart from it: the last to let go may free it.
pub(crate) struct RunTasksHolding(
    #[cfg(all(any(feature = "test-util", test), not(lithia_loom)))] Option<Arc<AtomicUsize>>,
);

impl RunTasksHolding {
    pub(crate) fn new() -> RunTasksHolding {
        RunTasksHolding(
            #[cfg(all(any(feature = "test-util", test), not(lithia_loom)))]
            None,
        )
    }

    /// Counts a run task, or a load's, until the note is dropped.
    #[cfg(all(any(feature = "test-util", test), not(lithia_loom)))]
    fn note(&mut self) -> RunTaskNote {
        let count: &Arc<AtomicUsize> = self.0.get_or_insert_with(Arc::default);
        count.fetch_add(1, Ordering::SeqCst);
        RunTaskNote(count.clone())
    }

    /// Whether a run task or a load's task holds the node.
    #[cfg(any(feature = "test-util", lithia_loom, test))]
    pub(crate) fn any(&self) -> bool {
        #[cfg(not(lithia_loom))]
        return self.0.as_ref().is_some_and(|count: &Arc<AtomicUsize>| count.load(Ordering::SeqCst) > 0);
        #[cfg(lithia_loom)]
        false
    }
}

/// One run task or load's task counted.
pub(crate) struct RunTaskNote(#[cfg(all(any(feature = "test-util", test), not(lithia_loom)))] Arc<AtomicUsize>);

#[cfg(all(any(feature = "test-util", test), not(lithia_loom)))]
impl Drop for RunTaskNote {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        crate::testing::progress::bump();
    }
}

/// A run task's strong reference to its node, or a load's task's (spec §10.1).
pub(crate) struct RunTaskReference {
    node: NodeRef,
    /// Dropped after `node`, as the fields' order has it.
    _note: RunTaskNote,
}

impl RunTaskReference {
    #[inline]
    pub(crate) fn new(node: NodeRef) -> RunTaskReference {
        #[cfg(all(any(feature = "test-util", test), not(lithia_loom)))]
        let note: RunTaskNote = node.scheduling().lock().run_tasks_holding.note();
        #[cfg(not(all(any(feature = "test-util", test), not(lithia_loom))))]
        let note: RunTaskNote = RunTaskNote();
        RunTaskReference { node, _note: note }
    }

    /// The reference of a run task, or a load's, whose node is `node`, if it lives.
    #[inline]
    pub(crate) fn upgrade(node: &WeakNodeRef) -> Option<RunTaskReference> {
        node.upgrade().map(RunTaskReference::new)
    }
}

impl std::ops::Deref for RunTaskReference {
    type Target = NodeRef;
    #[inline]
    fn deref(&self) -> &NodeRef {
        &self.node
    }
}
