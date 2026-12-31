// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Free functions of the public API (spec §3.5).

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;

use tokio::runtime::Handle;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::NodeHandle;
use crate::api::task;
use crate::engine::context::{self, BatchTarget, Frame};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::landing::stamp_version;
use crate::engine::graph::propagation_window::PropagationWindows;
use crate::engine::graph::scope;
use crate::engine::graph::scope::{Scope, ScopeToken};
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::protocol::batch::{self, Batch, Deferred};
use crate::engine::sync::MutexGuard;
use crate::{Dispose, DisposedError, JoinHandle, Reflow, engine::lifetime::dispose as disposal, engine::protocol};

/// Delivers the pending batch, then waits until every run in the caller's scope has ended or suspended.
/// `lithia::flush().await;` never waits for async results; tests use `lithia::testing::settled`.
pub async fn flush() {
    let pending: Option<(Batch, BatchTarget)> = protocol::deliver::take_pending();
    let (scope, windows): (Option<Arc<Scope>>, PropagationWindows) = match pending {
        None => (Some(scope::foreign_task_scope()), PropagationWindows::new()),
        Some((batch, BatchTarget::Scope(scope))) => {
            // The writer runs what its write readies while it waits (spec §11.4, step 4).
            crate::engine::exec::fast_path::FlushWriter::new(batch, scope.clone()).await;
            (Some(scope), PropagationWindows::new())
        }
        Some((batch, target)) => (None, protocol::deliver::deliver(&target, batch)),
    };
    if let Some(scope) = scope {
        scope.wait_settled().await;
    }
    for window in windows {
        window.wait_subtree().await;
    }
}

/// Raises the node's version and reruns it after any run in flight; its children rerun even on an equal value.
/// `lithia::reflow(&doubled);` from the node's own body, or of an output, reruns only the children.
#[track_caller]
pub fn reflow<N: Reflow>(node: &N) {
    let handle: NodeHandle = node.__lithia_reflow_node();
    if try_reflow(node).is_err() {
        panic!("lithia: reflow of a disposed node ({})", handle.node.site_of(handle.output_index));
    }
}

/// Like `reflow`, but returns `Err(DisposedError)` instead of panicking on a ghost.
/// `assert_eq!(lithia::try_reflow(&disposed), Err(lithia::DisposedError));`
#[track_caller]
pub fn try_reflow<N: Reflow>(node: &N) -> Result<(), DisposedError> {
    context::assert_not_in_closure("lithia::reflow");
    let handle: NodeHandle = node.__lithia_reflow_node();
    if context::suppressed(handle.node.identity().id) {
        // A cut writer's rerun: it reflowed this node already in the propagation window it was cut in.
        return if handle.visible_state().is_ghost() { Err(DisposedError) } else { Ok(()) };
    }
    let output: Option<SubNode> = handle.output_index.map(SubNode::part_at);
    if output.is_none() && handle.node.is_constant() {
        // It can't rerun, and its children have its value.
        return Ok(());
    }
    let stamp: Stamp = {
        let _write: MutexGuard<'_, ()> = handle.node.scheduling().write_lock.lock();
        if handle.visible_state().is_ghost() {
            return Err(DisposedError);
        }
        // A reflow changes the node's own value, so each child that reads it reruns; one of an output, that output's
        // (spec §7.6, Reflow).
        match output {
            Some(output) => stamp_version(handle.node.as_node(), &[output]),
            None => stamp_version(handle.node.as_node(), &handle.node.own_value()),
        }
    };
    match output {
        // A write to it as far as its host-node's children see, whose body did not run (spec §3.7 rule 4).
        Some(output) => batch::record_write(&handle.node, stamp, SubNodesChanged::one(output)),
        None => batch::record_reflow(&handle.node, stamp),
    }
    Ok(())
}

/// Stops the node, or the output, and its current run, regardless of handles; its children keep their values, and rerun
/// only for a change made before. ⚠ Use-after-free hazard: remaining handles become ghosts. `lithia::dispose(&cache);`
#[track_caller]
pub fn dispose<N: Dispose>(node: &N) {
    let handle: NodeHandle = node.__lithia_dispose_node();
    disposal::dispose(&handle.node, handle.output_index);
}

/// Runs `f` once the current batch's propagation window has settled:
/// [spec §7.1](https://lilybw.com/lithia/spec/#71-seeds-and-propagation-windows). `defer(move || done.set(true));`
pub fn defer(f: impl FnOnce() + Send + 'static) {
    let token: ScopeToken = ScopeToken::take(context::current_scope());
    let runtime: Option<Handle> = Handle::try_current().ok();
    batch::record_defer(Deferred { f: Box::new(f), token, runtime });
}

/// Comparator for the `equals` option, using `PartialEq`.
/// `let n: SourceHandle<i32> = node!(0, { equals: lithia::eq });`
pub fn eq<K: PartialEq>(old: &K, new: &K) -> bool {
    old == new
}

/// Spawns a task that roots its own scope and whose polls form batches; it starts with an empty writer set.
/// `let total: u64 = lithia::spawn(async move { count.set(1); sum().await }).await?;`
pub fn spawn<F>(fut: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    JoinHandle::new(tokio::spawn(task::scope(fut)))
}

/// Runs blocking work on the runtime's blocking pool in the caller's scope; from a body, its writes count as the run's.
/// `lithia::spawn_blocking(move || count.set(heavy())).await?;`
pub fn spawn_blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> JoinHandle<R> {
    let target: BatchTarget = context::with_frame(|frame: Option<&Frame>| {
        frame.map_or_else(|| BatchTarget::Scope(scope::foreign_task_scope()), |frame: &Frame| frame.target.clone())
    });
    JoinHandle::new(tokio::task::spawn_blocking(move || {
        let frame: Frame = Frame::new(target.clone());
        let result: std::thread::Result<R> = context::entered(&frame, || catch_unwind(AssertUnwindSafe(f)));
        let batch: Batch = frame.take_batch();
        drop(frame);
        protocol::deliver::deliver(&target, batch);
        match result {
            Ok(value) => value,
            Err(panic) => resume_unwind(panic),
        }
    }))
}
