// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The cut reruns a node owes, for `lithia::testing::settled` to wait for (spec §7.4, §11.3). Without `test-util`,
//! nothing.

use crate::engine::graph::node::NodeRef;

/// How many cut reruns of a node wait for the propagation window they were cut in to settle, kept under its scheduling
/// lock: from the cut until the rerun's entry is open, or it turns out there is none to come.
pub(crate) struct CutRerunsOwed(#[cfg(any(feature = "test-util", lithia_loom, test))] u32);

impl CutRerunsOwed {
    pub(crate) const fn new() -> CutRerunsOwed {
        CutRerunsOwed(
            #[cfg(any(feature = "test-util", lithia_loom, test))]
            0,
        )
    }

    /// Notes a cut, whose rerun is to come.
    #[inline]
    pub(crate) fn note_cut(&mut self) {
        #[cfg(any(feature = "test-util", lithia_loom, test))]
        {
            self.0 += 1;
        }
    }

    /// Whether a rerun is still to come.
    #[cfg(any(feature = "test-util", lithia_loom, test))]
    pub(crate) fn any(&self) -> bool {
        self.0 > 0
    }
}

/// Notes that a cut rerun of `node` has its entry, or never will.
#[inline]
#[cfg_attr(not(any(feature = "test-util", lithia_loom, test)), allow(unused_variables))]
pub(crate) fn note_seeded(node: &NodeRef) {
    #[cfg(any(feature = "test-util", lithia_loom, test))]
    {
        node.scheduling().lock().cut_reruns_owed.0 -= 1;
    }
}
