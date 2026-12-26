// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The first poll of a load belongs to the windows of the poll that handed the load over: the node's children wait there
//! for both, so a value that is there at once reaches them with the items beside it (spec §3.6, §7.3 item 2).

use std::sync::Arc;

use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{NodeRef, Readers};
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindowTokens};
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::protocol::after_unlock::{AfterUnlock, drain};
use crate::engine::protocol::deliver::ServedPropagationWindows;
use crate::engine::protocol::propagate::{Carry, frame, release_children};

/// The windows one load is first polled in, each open until that poll has ended, and the children that wait for it.
pub(crate) struct WindowsOfFirstPoll {
    windows: ServedPropagationWindows,
    /// The edges of the node's children, by window, each of which owes one more release.
    waiting: Vec<Readers>,
}

impl WindowsOfFirstPoll {
    /// Has the children of `node` wait in `windows`, which are open, for the first poll of a load of `node`.
    pub(crate) fn wait_in(node: &NodeRef, windows: &ServedPropagationWindows) -> WindowsOfFirstPoll {
        let mut work: AfterUnlock = AfterUnlock::default();
        let wait_in = |(window, _): &(Arc<PropagationWindow>, WriterSet)| -> Readers {
            window.open_token();
            let readers: Readers = node.scheduling().readers(&SubNodesChanged::Every);
            frame(node.as_node(), &readers, window, &mut work);
            readers
        };
        let waiting: Vec<Readers> = windows.iter().map(wait_in).collect();
        drain(&mut work);
        WindowsOfFirstPoll { windows: windows.clone(), waiting }
    }

    /// The windows, to deliver into what the poll did.
    pub(crate) fn windows(&self) -> &ServedPropagationWindows {
        &self.windows
    }

    /// The poll has ended and is delivered, or never comes: the children of `node`, if it is still there, wait for it no
    /// more. Tokens for the caller to close once it holds no strong reference to the node.
    pub(crate) fn poll_has_ended(self, node: Option<&NodeRef>) -> PropagationWindowTokens {
        let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
        let mut work: AfterUnlock = AfterUnlock::default();
        for ((window, writers), waiting) in self.windows.into_iter().zip(self.waiting) {
            if let Some(node) = node {
                // The poll's own delivery brought what it changed.
                let nothing: Carry<'_> = Carry { stamp: Stamp::NONE, since: Stamp::NONE, uncounted: None };
                release_children(node.as_node(), waiting, window.id, nothing, &writers, None, &mut work);
            }
            tokens.push(window);
        }
        drain(&mut work);
        tokens
    }
}
