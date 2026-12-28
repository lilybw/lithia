// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The first poll of a load belongs to the windows of the poll that handed the load over: the node's children wait there
//! for both, so a value that is there at once reaches them with the items beside it (spec §3.6, §7.3 item 2).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::access::sub_nodes::SubNode;
use crate::engine::graph::ids::{self, Stamp, WriterId};
use crate::engine::graph::node::{NodeRef, Readers, WeakNodeRef};
use crate::engine::graph::propagation_window::{PropagationWindow, PropagationWindowTokens};
use crate::engine::graph::scheduling::run_slot::{ServedList, merge_served};
use crate::engine::graph::scheduling::{SchedulingLockGuard, SchedulingState};
use crate::engine::graph::sets::WriterSet;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::protocol::after_unlock::{
    AfterUnlock, Release, drain, drain_returning_tokens, look_for_rest, release_or_fold,
};
use crate::engine::protocol::deliver::{OwnItem, ServedPropagationWindows, deliver_item};
use crate::engine::protocol::lifecycle::address_releases;
use crate::engine::protocol::propagate::{brought_since, frame};

/// The windows a poll handed a load over in, or a load was promoted in, each open until these are let go of.
struct WindowsOfFirstPoll {
    node: WeakNodeRef,
    /// The output the load was for, by its index; none for the node's own value.
    output: Option<u32>,
    windows: ServedPropagationWindows,
    /// The edges of the node's children, by window, each of which owes one more release; none for a share, which holds
    /// the windows alone.
    waiting: Option<Vec<Readers>>,
}

/// Windows that wait for the first polls of what an output awaits. The output holds them, whichever load they came
/// with, so one dropped before its first poll has ended leaves them to what takes its place (spec §3.6, §7.2).
#[must_use = "windows held stay open until they are let go of"]
#[derive(Default)]
pub(crate) struct HeldWindows(Vec<WindowsOfFirstPoll>);

impl HeldWindows {
    /// Has the children of `node` wait in `windows`, which are open, for the first poll of a load of its `output`.
    pub(crate) fn wait_in(node: &NodeRef, output: Option<u32>, windows: &ServedPropagationWindows) -> HeldWindows {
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
        let node: WeakNodeRef = Arc::downgrade(node);
        HeldWindows(vec![WindowsOfFirstPoll { node, output, windows: windows.clone(), waiting: Some(waiting) }])
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Takes over `other`'s windows.
    pub(crate) fn append(&mut self, mut other: HeldWindows) {
        self.0.append(&mut other.0);
    }

    /// The same windows held once more, for a poll to deliver into while the output goes on holding them.
    pub(crate) fn shared(&self) -> HeldWindows {
        let share = |held: &WindowsOfFirstPoll| -> WindowsOfFirstPoll {
            for (window, _) in &held.windows {
                window.open_token();
            }
            let (node, output): (WeakNodeRef, Option<u32>) = (held.node.clone(), held.output);
            WindowsOfFirstPoll { node, output, windows: held.windows.clone(), waiting: None }
        };
        HeldWindows(self.0.iter().map(share).collect())
    }

    /// Takes out those held for `output` of `node`; another output's are for its value alone (spec §7.3 item 3).
    pub(crate) fn take_those_of(&mut self, node: &NodeRef, output: Option<u32>) -> HeldWindows {
        let of_the_output = |held: &mut WindowsOfFirstPoll| {
            held.output == output && std::ptr::addr_eq(held.node.as_ptr(), Arc::as_ptr(node))
        };
        HeldWindows(self.0.extract_if(.., of_the_output).collect())
    }

    /// Each window once, with the writers of every chain it is held on, to deliver into what the poll did.
    pub(crate) fn windows(&self) -> ServedPropagationWindows {
        let mut windows: ServedPropagationWindows = ServedPropagationWindows::new();
        for (window, writers) in self.0.iter().flat_map(|held: &WindowsOfFirstPoll| &held.windows) {
            let is_it = |(known, _): &&mut (Arc<PropagationWindow>, WriterSet)| Arc::ptr_eq(known, window);
            let known: Option<&mut (Arc<PropagationWindow>, WriterSet)> = windows.iter_mut().find(is_it);
            match known {
                Some((_, joined)) => joined.union(writers),
                None => windows.push((window.clone(), writers.clone())),
            }
        }
        windows
    }

    /// Lets go of them, once what the first poll did is delivered there, or where nothing came of it: the children wait
    /// no more. Tokens for the caller to close once it holds no strong reference to the node.
    pub(crate) fn let_go(self) -> PropagationWindowTokens {
        if self.is_empty() {
            return PropagationWindowTokens::new();
        }
        let mut work: AfterUnlock = AfterUnlock::default();
        self.let_go_into(&mut work);
        drain_returning_tokens(&mut work)
    }

    /// As `let_go`, for the drain of `work` to carry out.
    pub(super) fn let_go_into(mut self, work: &mut AfterUnlock) {
        for WindowsOfFirstPoll { node, windows, waiting, .. } in std::mem::take(&mut self.0) {
            if let (Some(node), Some(waiting)) = (node.upgrade(), waiting) {
                for ((window, writers), readers) in windows.iter().zip(waiting) {
                    // It carries no change: what there is to bring was delivered.
                    work.release(Release {
                        from: node.clone(),
                        readers,
                        window: window.id,
                        carry: Stamp::NONE,
                        since: Stamp::NONE,
                        writers: writers.clone(),
                        origin: None,
                        uncounted: None,
                    });
                }
                first_poll_is_due_no_more(&node, work);
                work.drop_after_unlock(node);
            }
            for (window, _) in windows {
                work.closes.push(window);
            }
        }
    }

    /// Lets go of them once each has the value that took the place of the load it waited for, `writer`'s write if it is
    /// one of another node (spec §3.6, §7.4).
    pub(crate) fn bring_what_took_its_place(self, writer: Option<WriterId>) -> PropagationWindowTokens {
        for WindowsOfFirstPoll { node, output, windows, .. } in &self.0 {
            let Some(node) = node.upgrade().filter(|node: &NodeRef| !node.visible_state_of(*output).is_ghost()) else {
                continue;
            };
            if node.stabilize().is_some() {
                node.wake_state_streams();
            }
            let writer: Option<WriterId> = writer.filter(|writer: &WriterId| *writer != node.identity().writer);
            let on_the_chain = |(window, writers): &(Arc<PropagationWindow>, WriterSet)| {
                if let Some(writer) = writer {
                    window.log_write(writer, node.identity().id);
                }
                (window.clone(), writers.with(writer))
            };
            let windows: ServedPropagationWindows = windows.iter().map(on_the_chain).collect();
            let landed: Stamp = node.sub_node_stamp(SubNode::value_of(*output));
            let stamp: Stamp = landed.max(node.stabilized_stamp());
            let item: OwnItem<'_> = OwnItem { node: &node, stamp, since: landed.before() };
            deliver_item(&windows, item);
        }
        self.let_go()
    }
}

impl Drop for HeldWindows {
    /// Lets go of what a batch that is never delivered held, so its scope settles.
    fn drop(&mut self) {
        if !self.is_empty() {
            HeldWindows(std::mem::take(&mut self.0)).let_go().close();
        }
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
    if due.count > 0 {
        return;
    }
    if due.served.is_empty() {
        look_for_rest(node, sched, work);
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
    look_for_rest(node, sched, work);
}
