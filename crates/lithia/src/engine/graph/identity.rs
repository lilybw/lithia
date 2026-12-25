// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a node is, fixed as it is made (spec §5).

use std::sync::Arc;

use tokio::runtime::Handle;

use crate::Site;
use crate::api::options::Policies;
use crate::engine::graph::ids::{NodeId, WriterId};
use crate::engine::graph::scope::Scope;

/// What a node is: which one, where it was made and under what; nothing changes it while the node lives.
pub(crate) struct Identity {
    pub(crate) id: NodeId,
    pub(crate) site: &'static Site,
    /// The identity it writes under in writer sets: its id, or for a node created in a run, its
    /// lineage, which the same creation in the creator's next run shares (spec §7.4).
    pub(crate) writer: WriterId,
    pub(crate) scope: Arc<Scope>,
    /// The runtime its runs and deferred drops go to, taken as it is freed; none for a plain source that needs none
    /// (`expand/create.rs`, `needs_runtime`), and under loom, whose models run every task on their own executor.
    pub(crate) runtime: Option<Handle>,
    /// The options that shape its behaviour; part of a keyed node's identity.
    pub(crate) shape: Policies,
}

impl Identity {
    /// The runtime its runs and deferred drops go to, if it has one.
    #[inline]
    pub(crate) fn runtime(&self) -> Option<&Handle> {
        self.runtime.as_ref()
    }
}
