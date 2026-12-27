// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The first poll of a load belongs to the windows of the poll that handed the load over: the node's children wait there
//! for both, so a value that is there at once reaches them with the items beside it (spec §3.6, §7.3 item 2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::graph::ids::{self, Stamp};
use crate::engine::graph::node::{NodeRef, Readers};
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindowTokens};
use crate::engine::graph::scheduling::run_slot::{ServedList, merge_served};
use crate::engine::graph::scheduling::{SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::protocol::after_unlock::{AfterUnlock, drain, drain_returning_tokens, release_or_fold};
use crate::engine::protocol::deliver::ServedPropagationWindows;
use crate::engine::protocol::lifecycle::address_releases;
use crate::engine::protocol::propagate::{Carry, brought_since, frame, release_children};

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
        first_poll_is_due(node);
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
        if let Some(node) = node {
            first_poll_is_due_no_more(node, &mut work);
        }
        tokens.append(drain_returning_tokens(&mut work));
        tokens
    }
}

/// Counts one more first poll of a load of `node`, for which a propagation window whose change a run took in waits.
fn first_poll_is_due(node: &NodeRef) {
    if let Some(runs) = node.scheduling().lock().run_state_mut() {
        runs.first_polls_due.get_or_insert_default().count += 1;
    }
}

/// Counts one less; with the last, each propagation window that waited for them is released with the node's version,
/// unless a run took over meanwhile that has yet to release (spec §7.2).
pub(crate) fn first_poll_is_due_no_more(node: &NodeRef, work: &mut AfterUnlock) {
    let mut guard: SchedulingLockGuard<'_> = node.scheduling().lock();
    let sched: &mut SchedulingState = &mut guard;
    // A plain source has no run state: no change waits for a run of it.
    let Some(runs) = sched.run_state_mut() else { return };
    let Some(due) = runs.first_polls_due.as_deref_mut() else { return };
    due.count -= 1;
    if due.count > 0 || due.served.is_empty() {
        return;
    }
    let waited: ServedList = std::mem::take(&mut due.served);
    let version: Stamp = node.visible_state().version.load(Ordering::SeqCst);
    let mut released: usize = 0;
    let before: Stamp = ids::now();
    let stabilized: Stamp = node.stabilize();
    work.stabilized(node.as_node(), stabilized);
    for mut record in waited {
        record.carry = record.carry.max(version);
        let since: Stamp = brought_since(record.carry, before);
        record.carry = record.carry.max(stabilized);
        if let Some(owing) = runs.owing_a_release(record.window.id) {
            merge_served(owing, record);
            continue;
        }
        released += usize::from(release_or_fold(&mut runs.entries, node, &record, since, work));
        work.closes.add(record.window, record.tokens);
    }
    address_releases(sched, work, released);
}
