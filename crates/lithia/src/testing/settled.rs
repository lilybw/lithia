// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::testing::settled` and `lithia::testing::live_nodes`. Unstable: may change in any release.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::futures::Notified;

use crate::Readable;
use crate::engine::context;
use crate::engine::graph::ids::NodeId;
use crate::engine::graph::node::{NodeRef, WeakNodeRef};
use crate::engine::graph::scope::Scope;
use crate::testing::progress::{self, SettleSeq};

/// Delivers the pending batch, then waits until no write is on its way to the node's subtree and every
/// run and load in it, following creations and writes, has ended. Unstable. `lithia::testing::settled(&user).await;`
pub async fn settled<N: Readable>(node: &N) {
    if let Some((batch, target)) = crate::engine::protocol::deliver::take_pending() {
        crate::engine::protocol::deliver::deliver(&target, batch);
    }
    let root: NodeRef = node.__lithia_node().node;
    let waiter: progress::Waiter = progress::Waiter::new();
    loop {
        let notified: Notified<'_> = waiter.notify().notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let before: SettleSeq = waiter.seq();
        let quiet: bool = subtree_quiet(&root);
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
/// holds one for a moment; panics if that takes ten seconds. `assert_eq!(lithia::testing::live_nodes().await, before);`
pub async fn live_nodes() -> usize {
    let scope: Arc<Scope> = context::current_scope();
    let limit: Duration = Duration::from_secs(if cfg!(miri) { 1_800 } else { 10 });
    let began: Instant = Instant::now();
    let mut quiet: u32 = 0;
    while quiet < 3 {
        let (drops, holds): (usize, usize) = (crate::engine::lifetime::drops::queued(), scope.holds_for_now());
        quiet = if (drops, holds) == (0, 0) { quiet + 1 } else { 0 };
        assert!(
            quiet > 0 || began.elapsed() < limit,
            "lithia: live_nodes waited {limit:?}: {drops} drops are queued, and polls or stopped bodies hold nodes {holds} times"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    scope.live()
}

/// Whether `root`, its descendants and the nodes their runs created or wrote have no work left and
/// no unframed write on its way: waves first, then nodes parents first, each lock after its run (spec §7.2).
fn subtree_quiet(root: &NodeRef) -> bool {
    let mut closure: BTreeMap<NodeId, NodeRef> = BTreeMap::new();
    let mut stack: Vec<NodeRef> = vec![root.clone()];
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
