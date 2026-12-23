// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case W: reflow from a node's own body reruns its children, not the node (spec §7.4).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_w_reflow_from_its_own_body() {
    let base: usize = lithia::testing::live_nodes().await;
    let me: SourceHandle<Option<DerivedHandle<u32>>> = node!(None);
    let tick: SourceHandle<u32> = node!(0, { no_equals });
    // Counted outside lithia: a node the body wrote could not show a rerun that leaves its writes alone.
    let body_runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let child_runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let node: DerivedHandle<u32> = node!(
        |tick| {
            body_runs.fetch_add(1, Ordering::SeqCst);
            if let Some(handle) = &*me.get() {
                lithia::reflow(handle);
            }
            *tick.get()
        },
        { equals: lithia::eq },
    );
    let _child: DerivedHandle<()> = node!(|node| {
        child_runs.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    me.set(Some(node.clone())); // a value cycle, broken at the end (spec §10.1)
    tick.set(0); // the same value: only the reflow can reach the child
    lithia::flush().await;
    // The node did not rerun itself, not even as a cut writer; its child did.
    assert_eq!((body_runs.load(Ordering::SeqCst), child_runs.load(Ordering::SeqCst)), (2, 2));
    me.set(None);
    lithia::flush().await;
    drop((me, tick, node, _child));
    assert_eq!(lithia::testing::live_nodes().await, base); // nothing holds itself
}
