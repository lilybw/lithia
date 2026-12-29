// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::testing::settled` and `lithia::testing::live_nodes`. Unstable: may change in any release.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::futures::Notified;

use crate::Readable;
use crate::api::handle::NodeHandle;
use crate::engine::context;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::scope::Scope;
use crate::testing::progress::{self, SettleSeq};

/// Delivers the pending batch, then waits until no write is on its way to `node`'s subtree, a store's nodes included,
/// and every run and load in it has ended, those of what it creates and writes too. Unstable. `settled(&user).await;`
pub async fn settled<N: Readable>(node: &N) {
    if let Some((batch, target)) = crate::engine::protocol::deliver::take_pending() {
        crate::engine::protocol::deliver::deliver(&target, batch);
    }
    let mut roots: Vec<NodeRef> = Vec::new();
    node.__lithia_each_node(&mut |handle: NodeHandle| roots.push(handle.node));
    let waiter: progress::Waiter = progress::Waiter::new();
    loop {
        let notified: Notified<'_> = waiter.notify().notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let before: SettleSeq = waiter.seq();
        let quiet: bool = subtrees_quiet(&roots);
        let after: SettleSeq = waiter.seq();
        if quiet && before == after {
            return;
        }
        if before != after {
            continue;
        }
        tokio::select! {
            _ = &mut notified => {}
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }
}

/// Number of live nodes created in the caller's scope, once pending payload drops have run and no poll or stopped body
/// holds one for a moment. Exact once the scope has settled. `assert_eq!(lithia::testing::live_nodes().await, before);`
pub async fn live_nodes() -> usize {
    let scope: Arc<Scope> = context::current_scope();
    let mut quiet: u32 = 0;
    for _ in 0..10_000 {
        if crate::engine::lifetime::drops::queued() == 0 && !scope.is_held_for_now() {
            quiet += 1;
            if quiet >= 3 {
                break;
            }
        } else {
            quiet = 0;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    scope.live()
}

/// Whether `roots`, their descendants and the nodes their runs created or wrote have no work left and
/// no unframed write on its way: waves first, then nodes parents first, each lock after its run (spec §7.2).
fn subtrees_quiet(roots: &[NodeRef]) -> bool {
    let mut closure: BTreeMap<NodeId, NodeRef> = BTreeMap::new();
    let mut stack: Vec<NodeRef> = roots.to_vec();
    while let Some(node) = stack.pop() {
        if closure.contains_key(&node.identity().id) {
            continue;
        }
        let reached: Vec<NodeRef> = node.scheduling().lock().trace.reached();
        stack.extend(node.scheduling().subscribers());
        stack.extend(reached);
        stack.extend(node.write_targets().iter().filter_map(WeakNodeRef::upgrade));
        closure.insert(node.identity().id, node);
    }
    // A settled wave synchronizes with nothing a word's reader loads, so the nodes' locks come after.
    !closure.values().any(crate::engine::graph::chain::wave_under_way)
        && closure.values().all(|node: &NodeRef| node.scheduling().lock().is_quiet() && !node.awaits_any_load())
}
